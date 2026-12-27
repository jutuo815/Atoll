// 文件名 / 中转站 / 截图 OCR 汇总查询，结果行的复制与打开。

use serde_json::{json, Value};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, OnceLock};

use crate::modules::stash;

use super::apps::{noisy, query_apps};

/// 在索引里按**文件名**找（只读索引文件，不碰磁盘、不读文件内容）
///
/// 排序：完全相等 > 前缀命中 > 中间命中；同一档里名字短的先、再按修改时间新的先。
/// 只返回前 `limit` 条——搜索窗是个启动器，不是文件管理器。
pub(crate) fn query_in(dir: &Path, needle: &str, limit: usize) -> Vec<Value> {
    let q = needle.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    // 纯英文字母的查询才走拼音首字母匹配（hyjy → 会议纪要）
    let q_py = q.chars().all(|c| c.is_ascii_lowercase()) && q.chars().any(|c| c.is_ascii_alphabetic());

    let mut hits: Vec<(u8, usize, usize, i64, Value)> = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };

    for entry in rd.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("idx") {
            continue;
        }
        // 应用索引单独查（里面是绝对路径 + 首字母，不是 #目录 / 名字 格式）
        if path.file_name().and_then(|s| s.to_str()) == Some("apps.idx") {
            continue;
        }
        let Ok(f) = File::open(&path) else { continue };
        let mut cur = String::new();
        for line in BufReader::new(f).lines().map_while(Result::ok) {
            if let Some(d) = line.strip_prefix('#') {
                cur.clear();
                cur.push_str(d);
                continue;
            }
            let mut it = line.splitn(4, '\t');
            let (Some(mt), Some(sz), Some(name)) = (it.next(), it.next(), it.next()) else {
                continue;
            };
            let py_col = it.next();
            let low = name.to_lowercase();
            let mut score: Option<u8> = if low == q {
                Some(0)
            } else if low.starts_with(&q) {
                Some(1)
            } else if low.contains(&q) {
                Some(2)
            } else {
                None
            };
            if score.is_none() && q_py {
                let py_owned;
                let py = match py_col {
                    Some(p) => p,
                    None => {
                        // 老格式没第 4 列：现场算一次（够查就行）
                        py_owned = crate::engine::pinyin::initials(name);
                        &py_owned
                    }
                };
                if py == q {
                    score = Some(3);
                } else if py.starts_with(&q) {
                    score = Some(4);
                } else if py.contains(&q) {
                    score = Some(5);
                }
            }
            let Some(score) = score else {
                continue;
            };
            let full = if cur.is_empty() {
                name.to_string()
            } else {
                format!("{cur}\\{name}")
            };
            if noisy(&full) {
                continue;
            }
            hits.push((
                score,
                // 浅的先：`C:\Projects\README.md` 比 tk8.6/images/README 更可能是你要的
                full.matches('\\').count(),
                name.chars().count(),
                mt.parse::<i64>().unwrap_or(0),
                json!({
                    "name": name,
                    "path": full,
                    "dir": cur,
                    "size": sz.parse::<u64>().unwrap_or(0),
                    "mtime": mt.parse::<i64>().unwrap_or(0),
                    "kind": "file",
                }),
            ));
        }
    }

    hits.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(a.1.cmp(&b.1))
            .then(a.2.cmp(&b.2))
            .then(b.3.cmp(&a.3))
    });
    hits.truncate(limit);
    hits.into_iter().map(|(_, _, _, _, v)| v).collect()
}

/// 结果行的「复制」：普通文件复制路径；中转站条目复制内容回剪贴板；截图复制文件名
pub(crate) fn copy_result(path: &str) -> Result<String, String> {
    if let Some(rest) = path.strip_prefix("atoll-clip://") {
        let id = rest.parse::<i64>().map_err(|_| "条目编号不对".to_string())?;
        return crate::modules::clipboard::copy_item(id);
    }
    if let Some(name) = path.strip_prefix("atoll-shot://") {
        crate::modules::clipboard::set_text(name)?;
        return Ok("截图文件名已复制".into());
    }
    crate::modules::clipboard::set_text(path)?;
    Ok("路径已复制".into())
}

/// 直接查（给定索引目录；测试用）
#[allow(dead_code)]
pub(crate) fn query(needle: &str, limit: usize) -> Vec<Value> {
    query_in(&super::index_dir(), needle, limit)
}

struct QJob {
    q: String,
    limit: usize,
    reply: Sender<Result<Vec<Value>, String>>,
}

fn query_tx() -> &'static Mutex<Sender<QJob>> {
    static TX: OnceLock<Mutex<Sender<QJob>>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<QJob>();
        let _ = std::thread::Builder::new()
            .name("atoll-search-query".into())
            .spawn(move || {
                while let Ok(mut job) = rx.recv() {
                    // 合并：排队中的旧查询直接回"被取代"，只算最新一条
                    while let Ok(next) = rx.try_recv() {
                        let _ = job.reply.send(Err("superseded".into()));
                        job = next;
                    }
                    let res = query_all(&super::index_dir(), &job.q, job.limit, super::APPS_TTL_SECS);
                    let _ = job.reply.send(Ok(res));
                }
            });
        Mutex::new(tx)
    })
}

/// 搜索查询的公开入口：进单线程队列串行执行，调用方（IPC 命令）在自己的线程里等结果。
/// 同一时刻只有一个查询在读索引文件，不会并发打同一批 .idx。
pub(crate) fn query_async(q: &str, limit: usize) -> Result<Vec<Value>, String> {
    let (tx, rx) = mpsc::channel();
    query_tx()
        .lock()
        .map_err(|_| "搜索队列锁坏了".to_string())?
        .send(QJob {
            q: q.to_string(),
            limit,
            reply: tx,
        })
        .map_err(|_| "搜索线程没起来".to_string())?;
    rx.recv().map_err(|_| "搜索线程没回话".to_string())?
}

/// 汇总搜索（方案 §3.5）：应用 + 文件（名称 / 拼音首字母）+ 剪贴板中转站 + 截图 OCR 文字
pub(crate) fn query_all(dir: &Path, needle: &str, limit: usize, apps_ttl_secs: u64) -> Vec<Value> {
    let q = needle.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let scope = super::read_scope();
    // 配置上限：host 传入的 limit 为 None 或更大时用配置上限；两者都不在文件/应用范围就直接返回空
    let limit = limit.min(scope.max_results);
    let mut out: Vec<Value> = Vec::new();

    if scope.apps {
        // 应用排最前：搜「chrome」「wx」时快捷方式最可能是要打开的东西
        let apps = query_apps(dir, &q, 6.min(limit), apps_ttl_secs);
        out.extend(apps);
    }

    if scope.files {
        let files = query_in(dir, needle, limit);
        out.extend(files);
    }

    if scope.stash || scope.ocr {
        // 剪贴板中转站历史（文字 / 文件名 / 图片 OCR 文字）
        if let Ok(entries) = stash::with_store(|store| {
            let kind_label = |k: &str| match k {
                "text" => "文本",
                "image" => "图片",
                "files" => "文件",
                _ => "内容",
            };
            let mut entries: Vec<Value> = Vec::new();
            if scope.stash {
                for it in store.find(&q, 8) {
                    let id = it["id"].as_i64().unwrap_or(0);
                    if id == 0 {
                        continue;
                    }
                    let kind = it["kind"].as_str().unwrap_or("");
                    let source = it["source"].as_str().unwrap_or("");
                    let dir_s = if source.is_empty() {
                        format!("剪贴板中转站 · {}", kind_label(kind))
                    } else {
                        format!("剪贴板中转站 · {} · 来自 {}", kind_label(kind), source)
                    };
                    entries.push(json!({
                        "name": it["preview"],
                        "path": format!("atoll-clip://{id}"),
                        "dir": dir_s,
                        "size": 0,
                        "mtime": it["at"],
                        "kind": "clip",
                        "clip_id": id,
                    }));
                }
            }
            if scope.ocr {
                // 截图里 OCR 认出来的文字
                for sh in store.shot_ocr_find(&q, 6) {
                    let name = sh["name"].as_str().unwrap_or("");
                    entries.push(json!({
                        "name": format!("截图文字：{}", sh["text"].as_str().unwrap_or("")),
                        "path": format!("atoll-shot://{name}"),
                        "dir": "截图 · OCR 识别出的文字",
                        "size": 0,
                        "mtime": sh["at"],
                        "kind": "shot",
                    }));
                }
            }
            Ok(entries)
        }) {
            out.extend(entries);
        }
    }
    out.truncate(limit);
    out
}

fn is_unc_path(path: &str) -> bool {
    let t = path.trim();
    t.starts_with(r"\\") || t.starts_with("//")
}

fn is_dangerous_executable(p: &std::path::Path) -> bool {
    let Some(ext) = p.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "exe"
            | "bat"
            | "cmd"
            | "ps1"
            | "vbs"
            | "vbe"
            | "js"
            | "jse"
            | "msi"
            | "msp"
            | "scr"
            | "com"
            | "pif"
            | "lnk"
            | "hta"
            | "reg"
            | "msc"
            | "wsf"
            | "wsh"
            | "url"
            | "jar"
            | "py"
            | "pyw"
            | "chm"
            | "iso"
            | "msix"
            | "appx"
            | "cpl"
            | "inf"
    )
}

/// 路径中夹带双引号或 ASCII 控制字符（回车/换行/制表/ESC 等）时拒绝打开：
/// 这类路径通常用于注入命令行参数或绕过ShellExecute 转义。
fn has_illegal_path_char(path: &str) -> bool {
    path.chars().any(|c| c == '"' || c.is_ascii_control())
}

/// 仅当路径是开始菜单或桌面目录下的应用快捷方式（.lnk/.url）时，才允许 `action=focus/new` 直接启动；
/// 任意目录下的 .exe/.bat/.cmd 或非信任位置快捷方式仍强制走资源管理器定位，防止绕过可执行文件保护。
fn is_trusted_app_shortcut(p: &std::path::Path) -> bool {
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "lnk" | "url") {
        return false;
    }
    let norm = p.to_string_lossy().to_ascii_lowercase().replace('/', "\\");
    norm.contains("\\microsoft\\windows\\start menu\\programs\\")
        || norm.contains("\\desktop\\")
}

fn should_force_reveal(p: &std::path::Path, reveal: bool, action: &str) -> bool {
    if reveal {
        return true;
    }
    let trusted_app = matches!(action, "focus" | "new") && is_trusted_app_shortcut(p);
    is_dangerous_executable(p) && !trusted_app
}

/// 用系统默认程序打开一个文件 / 在资源管理器里定位它（仅测试用便捷包装）
#[cfg(test)]
pub(crate) fn hit(path: &str, reveal: bool) -> Result<String, String> {
    hit_with_action(path, reveal, None)
}

/// 带「应用打开方式」的命中：
/// - action = "focus"：先尝试把同名应用已在运行的窗口提到前台，没在跑再正常启动；
/// - action = "new"：显式要求启动新实例，直接 ShellExecute 打开快捷方式/程序；
/// - 其它（含 None）：沿用原有安全策略（可执行/脚本类只在资源管理器里定位）。
pub(crate) fn hit_with_action(
    path: &str,
    reveal: bool,
    app_action: Option<&str>,
) -> Result<String, String> {
    // 搜索结果里的中转站条目 / 截图条目：不是文件系统路径
    if let Some(rest) = path.strip_prefix("atoll-clip://") {
        let id = rest.parse::<i64>().map_err(|_| "条目编号不对".to_string())?;
        return crate::modules::clipboard::copy_item(id);
    }
    if let Some(name) = path.strip_prefix("atoll-shot://") {
        return crate::modules::clip::open_shot(name);
    }
    if is_unc_path(path) {
        return Err("出于安全原因，禁止直接打开网络 UNC 路径".into());
    }
    if has_illegal_path_char(path) {
        return Err("出于安全原因，路径包含非法字符（双引号或控制字符）".into());
    }
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let p = std::path::Path::new(path);
        if !p.exists() {
            return Err("这个文件已经不在了（索引可能已过期，过期后会自动重建，请稍后再搜）".into());
        }
        let action = app_action.unwrap_or("").trim();
        let app_intent = !reveal
            && matches!(action, "focus" | "new")
            && is_trusted_app_shortcut(p);
        if app_intent && action == "focus" {
            if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                if !stem.trim().is_empty() {
                    if let Ok(msg) = crate::engine::activate::focus_agent(stem, None, None) {
                        return Ok(msg);
                    }
                }
            }
            // 没在跑 → 继续往下走正常启动
        }
        // 可执行程序或脚本文件默认仅在资源管理器中定位，避免搜索接口被滥用为任意命令执行；
        // 仅当命中开始菜单 / 桌面的受信任快捷方式（.lnk/.url）且显式指定 focus/new 时才允许直接启动。
        let effective_reveal = should_force_reveal(p, reveal, action);
        let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };

        let (file, params, verb) = if effective_reveal {
            (
                "explorer.exe".to_string(),
                format!("/select,\"{}\"", p.display()),
                "open".to_string(),
            )
        } else {
            (p.display().to_string(), String::new(), "open".to_string())
        };

        let wf = wide(&file);
        let wp = wide(&params);
        let wv = wide(&verb);
        let h = unsafe {
            ShellExecuteW(
                None,
                PCWSTR(wv.as_ptr()),
                PCWSTR(wf.as_ptr()),
                if params.is_empty() {
                    PCWSTR::null()
                } else {
                    PCWSTR(wp.as_ptr())
                },
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        // ShellExecuteW 返回值 > 32 才算成功（历史约定）
        if h.0 as isize <= 32 {
            return Err(format!("系统没打开它（ShellExecute 返回 {}）", h.0 as isize));
        }
        Ok(if effective_reveal {
            format!("已在资源管理器里定位：{}", p.display())
        } else {
            format!("已打开：{}", p.display())
        })
    }
    #[cfg(not(windows))]
    {
        let _ = (path, reveal);
        Err("这个平台还没接打开文件".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dangerous_extensions_are_blocklisted() {
        for ext in [
            "exe", "bat", "cmd", "ps1", "vbs", "vbe", "js", "jse", "msi", "msp", "scr",
            "com", "pif", "lnk", "hta", "reg", "msc", "wsf", "wsh", "url", "jar", "py",
            "pyw", "chm", "iso", "msix", "appx", "cpl", "inf",
        ] {
            let name = format!("C:\\fake\\file.{ext}");
            let p = std::path::Path::new(&name);
            assert!(is_dangerous_executable(p), "{ext} 必须在危险名单");
        }
        for ext in ["txt", "png", "jpg", "pdf", "docx", "md", "json", "csv"] {
            let name = format!("C:\\fake\\file.{ext}");
            let p = std::path::Path::new(&name);
            assert!(!is_dangerous_executable(p), "{ext} 不应在危险名单");
        }
    }

    #[test]
    fn hit_rejects_quotes_control_chars_and_unc() {
        assert!(hit("C:\\fake\\file\"x.txt", false).is_err());
        assert!(hit("C:\\fake\\file\nx.txt", false).is_err());
        assert!(hit("C:\\fake\\file\t x.txt", false).is_err());
        assert!(hit(r"\\evil\share\file.txt", false).is_err());
    }

    #[test]
    fn illegal_char_detection_matches_quotes_and_control() {
        assert!(has_illegal_path_char("a\"b"));
        assert!(has_illegal_path_char("a\nb"));
        assert!(!has_illegal_path_char("C:\\fake\\file.txt"));
    }

    #[test]
    fn action_focus_new_cannot_bypass_reveal_for_arbitrary_executables() {
        // 任意目录的 .exe / .bat / .cmd / .lnk 即使带 action=new 或 focus 也必须强制定位，不能直接执行
        for path in [
            r"C:\Downloads\evil.exe",
            r"C:\Downloads\evil.bat",
            r"C:\Downloads\evil.cmd",
            r"C:\Downloads\evil.lnk",
            r"C:\Users\Admin\Desktop\script.bat",
            r"C:\Users\Admin\Desktop\tool.exe",
        ] {
            let p = std::path::Path::new(path);
            assert!(should_force_reveal(p, false, "new"), "{path} 不得绕过 reveal");
            assert!(should_force_reveal(p, false, "focus"), "{path} 不得绕过 reveal");
        }
        // 开始菜单与桌面快捷方式（.lnk / .url）在显式 focus/new 时允许直接打开
        for ok in [
            r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Cursor.lnk",
            r"C:\Users\Admin\Desktop\Atoll.lnk",
        ] {
            let p = std::path::Path::new(ok);
            assert!(!should_force_reveal(p, false, "focus"), "{ok} 应允许 focus");
            assert!(!should_force_reveal(p, false, "new"), "{ok} 应允许 new");
            assert!(should_force_reveal(p, true, "new"), "reveal=true 永远优先");
        }
    }
}
