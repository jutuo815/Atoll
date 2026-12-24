//! 数据与隐私命令域：目录 / 链接打开、配置导出导入、备份恢复、重置默认、日志、诊断包、截图清理、显示器列表。
//!
//! 所有命令只碰本机数据目录；导出凭据走 DPAPI 密文（或脱敏清空），绝不写明文 key。

use std::path::PathBuf;

use serde_json::Value;
use tauri::{Emitter, State};

use crate::engine::config::Config;
use crate::engine::module::Registry;
use crate::host::AtollState;

fn exports_dir() -> PathBuf {
    crate::engine::paths::data_dir().join("exports")
}

fn backups_dir() -> PathBuf {
    crate::engine::paths::data_dir().join("backups")
}

/// 文件名时间戳：`YYYYMMDD-HHMMSS`
fn timestamp_stamp() -> String {
    let t = crate::engine::clock::now();
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        t.year, t.month, t.day, t.hour, t.minute, t.second
    )
}

#[cfg(windows)]
fn shell_open(target: &str) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let file = wide(target);
    let verb = wide("open");
    let h = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if h.0 as isize <= 32 {
        Err(format!("系统没打开它（ShellExecute 返回 {}）", h.0 as isize))
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn shell_open(target: &str) -> Result<(), String> {
    let _ = target;
    Err("这个平台还没接打开文件".into())
}

/// 配置落盘后统一应用：模块开关 → 热键 → 重新落位 → 广播 cfg-changed。
fn apply_after_config(app: &tauri::AppHandle, registry: &Registry, cfg: &Config) {
    for (id, on) in cfg.modules.iter() {
        if registry.module(id).is_some() {
            registry.set_enabled(id, *on);
            if id == "agents" && !*on {
                crate::modules::agents::clear_active_agents();
            }
        }
    }
    crate::engine::hotkey::unregister_all();
    crate::host::hotkeys::setup_hotkeys(app, cfg);
    if let Err(e) = crate::host::win::reposition_atoll(app) {
        crate::host::log_line(&format!("[data] 落位失败：{e}"));
    }
    crate::host::log_emit_err("data cfg-changed", app.emit("atoll://cfg-changed", ()));
}

// ── 目录与链接 ────────────────────────────────────────────────────────────

/// 数据目录一览（供设置页「打开目录」跳转）。
#[tauri::command]
pub fn data_paths() -> Value {
    let d = crate::engine::paths::data_dir();
    serde_json::json!({
        "data_dir": d.display().to_string(),
        "config": crate::engine::paths::config_file().display().to_string(),
        "shots": crate::engine::paths::shots_dir().display().to_string(),
        "stash": crate::engine::paths::stash_dir().display().to_string(),
        "logs": crate::engine::paths::log_file().display().to_string(),
        "exports": exports_dir().display().to_string(),
    })
}

/// 打开数据目录下的子目录；sub 仅允许 config / shots / stash / exports / logs / 空。
#[tauri::command]
pub fn open_data_dir(sub: Option<String>) -> Result<String, String> {
    let sub = sub.unwrap_or_default();
    let dir = match sub.as_str() {
        "" | "config" => crate::engine::paths::config_file()
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(crate::engine::paths::data_dir),
        "shots" => crate::engine::paths::shots_dir(),
        "stash" => crate::engine::paths::stash_dir(),
        "exports" => exports_dir(),
        "logs" => crate::engine::paths::log_file()
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(crate::engine::paths::data_dir),
        other => return Err(format!("不允许打开的目录：{other}")),
    };
    std::fs::create_dir_all(&dir).map_err(|e| format!("建目录失败：{e}"))?;
    shell_open(&dir.display().to_string())?;
    Ok(dir.display().to_string())
}

/// 外部链接：只放行 https://，交给系统默认浏览器打开。
#[tauri::command]
pub fn open_url(url: String) -> Result<String, String> {
    let u = url.trim().to_string();
    if !u.starts_with("https://") {
        return Err("只允许打开 https:// 链接".into());
    }
    shell_open(&u)?;
    Ok(format!("已打开：{u}"))
}

// ── 配置导出 / 导入 ────────────────────────────────────────────────────────

/// 导出配置到 exports/atoll-config-<时间戳>.json。
/// include_secrets=true：凭据写 DPAPI 密文（不写明文 key）；false：脱敏后清空敏感字段。
#[tauri::command]
pub fn config_export(include_secrets: bool) -> Result<String, String> {
    let cfg = crate::host::config_snapshot().unwrap_or_default();
    std::fs::create_dir_all(exports_dir()).map_err(|e| format!("建导出目录失败：{e}"))?;
    let path = exports_dir().join(format!("atoll-config-{}.json", timestamp_stamp()));

    let value: Value = if include_secrets {
        let mut sealed = cfg.clone();
        if !sealed.clip.zen_key.is_empty() {
            sealed.clip.zen_key = crate::engine::secret::seal(&sealed.clip.zen_key)
                .map_err(|e| format!("zen_key 加密失败：{e}"))?;
        }
        if !sealed.clip.api_key.is_empty() {
            sealed.clip.api_key = crate::engine::secret::seal(&sealed.clip.api_key)
                .map_err(|e| format!("api_key 加密失败：{e}"))?;
        }
        if sealed.proxy_url.contains('@')
            && !sealed.proxy_url.starts_with(crate::engine::secret::PREFIX)
        {
            sealed.proxy_url = crate::engine::secret::seal(&sealed.proxy_url)
                .map_err(|e| format!("proxy_url 加密失败：{e}"))?;
        }
        serde_json::to_value(&sealed).map_err(|e| e.to_string())?
    } else {
        let mut masked = cfg.masked_for_ui();
        // 非凭据导出：key 一律清空；带认证的代理 URL 一并清空
        masked.clip.api_key = String::new();
        masked.clip.zen_key = String::new();
        if cfg.proxy_url.contains('@') {
            masked.proxy_url = String::new();
        }
        serde_json::to_value(&masked).map_err(|e| e.to_string())?
    };

    let text = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?;
    std::fs::write(&path, &text).map_err(|e| format!("写入失败：{e}"))?;
    Ok(path.display().to_string())
}

/// 解析导出目录里最新的配置文件（path 为空时）；校验路径存在。
fn resolve_export_path(path: &str) -> Result<PathBuf, String> {
    let path = path.trim();
    if path.is_empty() {
        let mut files: Vec<PathBuf> = std::fs::read_dir(exports_dir())
            .map_err(|e| format!("读导出目录失败：{e}"))?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().and_then(|x| x.to_str()) == Some("json"))
            .collect();
        files.sort();
        files
            .last()
            .cloned()
            .ok_or_else(|| "导出目录里还没有配置文件".into())
    } else {
        let p = PathBuf::from(path);
        if !p.is_file() {
            return Err("指定的配置文件不存在".into());
        }
        Ok(p)
    }
}

/// 从导出 JSON 导入配置：占位符密钥沿用当前值，归一化落盘后走统一应用流程。
/// 解析失败 / 非法 JSON 报错，且不改动现状。
#[tauri::command]
pub async fn config_import(
    app: tauri::AppHandle,
    state: State<'_, AtollState>,
    path: Option<String>,
) -> Result<String, String> {
    let target = resolve_export_path(path.as_deref().unwrap_or(""))?;
    let text = std::fs::read_to_string(&target).map_err(|e| format!("读取配置文件失败：{e}"))?;
    let mut next: Config = serde_json::from_str(&text).map_err(|e| format!("配置 JSON 非法：{e}"))?;
    next.unseal_secrets();

    let registry = state.registry.clone();
    let cfg_handle = state.cfg.clone();
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<String, String> {
        {
            let mut current = cfg_handle.lock().map_err(|_| "配置锁坏了")?;
            next.restore_masked_secrets(&current);
            next.normalize();
            next.save()?;
            crate::modules::quota::remote::set_custom_proxy(&next.proxy_url);
            *current = next.clone();
        }
        apply_after_config(&app2, &registry, &next);
        Ok(format!("已导入配置：{}", target.display()))
    })
    .await
    .map_err(|e| format!("导入任务失败：{e}"))?
}

// ── 备份 / 恢复 / 重置 ────────────────────────────────────────────────────

/// 把 config.json 与 quota-accounts.json 复制到 backups/backup-<时间戳>/。
#[tauri::command]
pub fn config_backup() -> Result<String, String> {
    let dir = backups_dir().join(format!("backup-{}", timestamp_stamp()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("建备份目录失败：{e}"))?;
    let cfg = crate::engine::paths::config_file();
    if cfg.exists() {
        std::fs::copy(&cfg, dir.join("config.json"))
            .map_err(|e| format!("复制 config.json 失败：{e}"))?;
    }
    let qa = crate::engine::paths::quota_accounts_file();
    if qa.exists() {
        std::fs::copy(&qa, dir.join("quota-accounts.json"))
            .map_err(|e| format!("复制 quota-accounts.json 失败：{e}"))?;
    }
    Ok(dir.display().to_string())
}

/// 解析备份目录（path 为空时取 backups/ 下最新的备份目录）。
fn resolve_backup_dir(path: &str) -> Result<PathBuf, String> {
    let path = path.trim();
    if path.is_empty() {
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(backups_dir())
            .map_err(|e| format!("读备份目录失败：{e}"))?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir() && p.join("config.json").is_file())
            .collect();
        dirs.sort();
        dirs.last()
            .cloned()
            .ok_or_else(|| "备份目录里还没有可恢复的备份".into())
    } else {
        let p = PathBuf::from(path);
        if !p.join("config.json").is_file() {
            return Err("备份目录里没有 config.json".into());
        }
        Ok(p)
    }
}

/// 从备份目录恢复：先备份当前，再覆盖 config.json（账号文件存在则一并带回），重载并应用。
#[tauri::command]
pub async fn config_restore(
    app: tauri::AppHandle,
    state: State<'_, AtollState>,
    path: Option<String>,
) -> Result<String, String> {
    let dir = resolve_backup_dir(path.as_deref().unwrap_or(""))?;
    let src_cfg = dir.join("config.json");
    // 先自动备份当前配置，避免恢复坏备份无法回退
    let backup = config_backup()?;
    let text = std::fs::read_to_string(&src_cfg).map_err(|e| format!("读取备份配置失败：{e}"))?;
    let mut next: Config = serde_json::from_str(&text).map_err(|e| format!("备份配置 JSON 非法：{e}"))?;
    next.unseal_secrets();

    let src_qa = dir.join("quota-accounts.json");
    if src_qa.is_file() {
        let dst_qa = crate::engine::paths::quota_accounts_file();
        std::fs::copy(&src_qa, &dst_qa).map_err(|e| format!("复制 quota-accounts.json 失败：{e}"))?;
    }

    let registry = state.registry.clone();
    let cfg_handle = state.cfg.clone();
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<String, String> {
        {
            let mut current = cfg_handle.lock().map_err(|_| "配置锁坏了")?;
            next.restore_masked_secrets(&current);
            next.normalize();
            next.save()?;
            crate::modules::quota::remote::set_custom_proxy(&next.proxy_url);
            *current = next.clone();
        }
        apply_after_config(&app2, &registry, &next);
        Ok(format!("已从备份恢复（当前配置已先备份到 {backup}）"))
    })
    .await
    .map_err(|e| format!("恢复任务失败：{e}"))?
}

/// 全部恢复默认：先自动备份当前，写 Config::default()，模块目录全部启用，热键 / 落位 / 广播跟随。
/// 用户数据文件（截图 / 中转站 / 账号 / 历史）保留不动。
#[tauri::command]
pub async fn config_reset_all(
    app: tauri::AppHandle,
    state: State<'_, AtollState>,
) -> Result<String, String> {
    let backup = config_backup()?;
    let next = Config::default();
    let registry = state.registry.clone();
    let cfg_handle = state.cfg.clone();
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<String, String> {
        {
            let mut current = cfg_handle.lock().map_err(|_| "配置锁坏了")?;
            next.save()?;
            crate::modules::quota::remote::set_custom_proxy(&next.proxy_url);
            *current = next.clone();
        }
        // 模块默认全部启用（catalog 全量）
        for item in registry.catalog() {
            registry.set_enabled(&item.id, true);
        }
        apply_after_config(&app2, &registry, &next);
        Ok(format!("已恢复默认设置（原配置备份到 {backup}；用户数据文件未动）"))
    })
    .await
    .map_err(|e| format!("重置任务失败：{e}"))?
}

/// 「恢复本页默认值」：返回该设置页对应配置子树（JSON 片段），由前端合并保存。
#[tauri::command]
pub fn config_page_defaults(page: String) -> Value {
    Config::page_defaults(&page)
}

// ── 日志 ───────────────────────────────────────────────────────────────────

/// 日志文件末尾 N 行（默认 200，clamp 1..=2000）。
#[tauri::command]
pub fn logs_tail(lines: Option<u32>) -> String {
    let n = lines.unwrap_or(200).clamp(1, 2000) as usize;
    let path = crate::engine::paths::log_file();
    let Ok(text) = std::fs::read_to_string(&path) else {
        return String::new();
    };
    let all: Vec<&str> = text.lines().collect();
    let start = all.len().saturating_sub(n);
    all[start..].join("\n")
}

/// 用默认程序打开日志文件（不存在先建空文件）。
#[tauri::command]
pub fn log_open() -> Result<String, String> {
    let path = crate::engine::paths::log_file();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if !path.exists() {
        let _ = std::fs::write(&path, "");
    }
    shell_open(&path.display().to_string())?;
    Ok(path.display().to_string())
}

// ── 诊断包 ─────────────────────────────────────────────────────────────────

/// 导出本机诊断包：版本 / 时间 / 脱敏配置 / 末尾 80 行日志 / 模块目录 / 额度诊断。
#[tauri::command]
pub fn diagnostics_export(state: State<'_, AtollState>) -> Result<String, String> {
    let cfg = crate::host::config_snapshot().unwrap_or_default();
    let now_ms = crate::engine::clock::unix_ms();
    let modules = serde_json::to_value(state.registry.catalog()).map_err(|e| e.to_string())?;
    let quota = crate::modules::quota::diagnostics::build_report(now_ms);
    let report = serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "generated_at": now_ms,
        "config": serde_json::to_value(cfg.masked_for_ui()).map_err(|e| e.to_string())?,
        "logs": logs_tail(Some(80)),
        "modules": modules,
        "quota": quota,
    });

    std::fs::create_dir_all(exports_dir()).map_err(|e| format!("建导出目录失败：{e}"))?;
    let path = exports_dir().join(format!("atoll-diagnostics-{}.json", timestamp_stamp()));
    let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    std::fs::write(&path, &text).map_err(|e| format!("写入失败：{e}"))?;
    Ok(path.display().to_string())
}

// ── 截图清理 / 显示器 ──────────────────────────────────────────────────────

/// 删除截图目录内的文件，返回删除数量消息。
#[tauri::command]
pub fn shots_clear() -> Result<String, String> {
    let cfg = crate::host::config_snapshot().unwrap_or_default();
    let dir = cfg.clip.save_dir.trim();
    let dir = if dir.is_empty() {
        crate::engine::paths::shots_dir()
    } else {
        PathBuf::from(dir)
    };
    let mut n = 0u32;
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            if e.path().is_file() && std::fs::remove_file(e.path()).is_ok() {
                n += 1;
            }
        }
    }
    Ok(format!("已清空截图目录，删除 {n} 个文件"))
}

/// 可用显示器名称列表（供设置页显示器下拉）；名称空则回退「主显示器 / 显示器 N」。
#[tauri::command]
pub fn monitors_list(app: tauri::AppHandle) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let push = |name: Option<String>, primary: bool, out: &mut Vec<String>| {
        let label = name.filter(|s| !s.is_empty()).unwrap_or_else(|| {
            if primary {
                "主显示器".into()
            } else {
                format!("显示器 {}", out.len() + 1)
            }
        });
        if !out.contains(&label) {
            out.push(label);
        }
    };
    if let Ok(ms) = app.available_monitors() {
        for m in ms {
            push(m.name().cloned(), false, &mut out);
        }
    }
    if let Ok(Some(p)) = app.primary_monitor() {
        push(p.name().cloned(), true, &mut out);
    }
    if out.is_empty() {
        out.push("主显示器".into());
    }
    out
}
