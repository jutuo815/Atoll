// 「设置 → Agent 接入」后端：自动探测本机 Agent + 安全合并安装/卸载 Hook + 联通自测
//
// 安全原则：
//   · 写任何配置文件前先备份 `<file>.atoll-bak.<时间戳>`，备份内容脱敏 `?token=`；
//   · 只增删带 Atoll 标记（127.0.0.1:<port>/hook/ 或 --hook 或 atoll-hook.ps1）的条目，
//     绝不破坏用户已有的其它 Hook；
//   · Claude Code 优先写入极速 CLI Hook（`atoll.exe --hook claude`），token 只留进程内存 /
//     bridge.json，不写进用户配置文件；
//   · Cursor / Codex / Gemini CLI / Windsurf 写入 `atoll.exe --hook <agent>`（零 PowerShell 冷启动）。

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::modules::agent_adapters::AgentAdapterSpec;
use crate::modules::agent_registry as registry;
use crate::modules::agent_store::{self, SessionRecord};
use crate::modules::agentbridge;

/// 设置页统一视图：单条「已添加的 Agent」（全部能测、能删）
#[derive(Clone, Debug, Serialize)]
pub struct ManagedAgent {
    pub id: String,
    pub app: String,
    /// "hook" | "probe" | "adapter"
    pub kind: String,
    pub mode_label: String,
    pub note: String,
    pub can_edit: bool,
    pub spec: Option<AgentAdapterSpec>,
}

/// 设置页统一视图：单条「本机可发现但尚未添加的 Agent」（只列本机实际装了的）
#[derive(Clone, Debug, Serialize)]
pub struct DiscoveredAgent {
    pub id: String,
    pub app: String,
    pub mode_label: String,
    pub note: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct AgentManageState {
    pub port: u16,
    pub listening: bool,
    pub added: Vec<ManagedAgent>,
    pub discovered: Vec<DiscoveredAgent>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AgentHookInfo {
    pub id: String,
    pub app: String,
    pub installed: bool,
    /// "http_hook" | "cmd_hook" | "probe" | "process"
    pub mode: String,
    pub hook_installed: bool,
    pub can_install: bool,
    pub config_path: String,
    pub note: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct AgentHooksStatus {
    pub port: u16,
    pub listening: bool,
    pub items: Vec<AgentHookInfo>,
}

fn home_dir() -> PathBuf {
    std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
}

fn self_exe_quoted() -> String {
    let exe = std::env::current_exe()
        .ok()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|| "atoll.exe".into());
    format!("\"{exe}\"")
}

fn is_atoll_entry(val: &Value) -> bool {
    let s = val.to_string();
    s.contains("/hook/claude")
        || s.contains("/hook/cursor")
        || s.contains("/hook/codex")
        || s.contains("/hook/gemini")
        || s.contains("/hook/windsurf")
        || s.contains("/hook/antigravity")
        || s.contains("atoll-hook.ps1")
        || s.contains("--hook ")
}

fn file_has_atoll_hook(p: &Path) -> bool {
    std::fs::read_to_string(p)
        .ok()
        .map(|s| {
            s.contains("/hook/claude")
                || s.contains("/hook/cursor")
                || s.contains("/hook/codex")
                || s.contains("/hook/gemini")
                || s.contains("/hook/windsurf")
                || s.contains("atoll-hook.ps1")
                || s.contains("--hook ")
        })
        .unwrap_or(false)
}

/// 脱敏 URL 查询参数里的 token：`?token=<secret>` / `&token=<secret>` → `token=***`。
/// 备份落盘前调用，避免桥接凭据随 `.atoll-bak.*` 明文残留。
fn mask_token_in_urls(text: &str) -> String {
    const TOKEN_KEY: &str = "token=";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(idx) = rest.find(TOKEN_KEY) {
        out.push_str(&rest[..idx]);
        let after = &rest[idx + TOKEN_KEY.len()..];
        let secret = after
            .split(['&', '"', ' ', '\\', '<', '>', '\r', '\n'])
            .next()
            .unwrap_or("");
        out.push_str(TOKEN_KEY);
        out.push_str("***");
        rest = &after[secret.len()..];
    }
    out.push_str(rest);
    out
}

fn backup_file(p: &Path) {
    if p.is_file() {
        let ts = crate::engine::clock::unix_ms() / 1000;
        let bak = PathBuf::from(format!("{}.atoll-bak.{ts}", p.display()));
        // 备份内容先脱敏 token，避免凭据随备份文件明文落盘。
        match std::fs::read_to_string(p) {
            Ok(raw) => {
                let _ = std::fs::write(&bak, mask_token_in_urls(&raw));
            }
            Err(_) => {
                let _ = std::fs::copy(p, bak);
            }
        }
    }
}

fn read_json_or_empty(p: &Path) -> Result<Value, String> {
    if !p.is_file() {
        return Ok(json!({}));
    }
    let raw = std::fs::read_to_string(p).map_err(|e| format!("读取失败：{e}"))?;
    if raw.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(&raw).map_err(|e| format!("JSON 格式异常：{e}"))
}

fn write_json_atomic(p: &Path, v: &Value) -> Result<(), String> {
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("建目录失败：{e}"))?;
    }
    backup_file(p);
    let text = serde_json::to_string_pretty(v).map_err(|e| e.to_string())?;
    let tmp = p.with_extension("json.atoll-tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("写入失败：{e}"))?;
    std::fs::rename(&tmp, p).map_err(|e| format!("落盘失败：{e}"))?;
    Ok(())
}

/// 探测所有主流 Agent 的安装与接入状态
pub fn hooks_status() -> AgentHooksStatus {
    let home = home_dir();
    let la = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let port = agentbridge::current_port();

    let claude_dir = home.join(".claude");
    let claude_cfg = claude_dir.join("settings.json");
    let claude_hook = file_has_atoll_hook(&claude_cfg);

    let cursor_dir = home.join(".cursor");
    let cursor_cfg = cursor_dir.join("hooks.json");
    let cursor_installed = cursor_dir.is_dir()
        || PathBuf::from(&la).join("Programs\\cursor\\Cursor.exe").is_file();
    let cursor_hook = file_has_atoll_hook(&cursor_cfg);

    let codex_dir = home.join(".codex");
    let codex_cfg = codex_dir.join("hooks.json");
    let codex_hook = file_has_atoll_hook(&codex_cfg);

    let gemini_dir = home.join(".gemini");
    let gemini_cfg = gemini_dir.join("settings.json");
    let gemini_hook = file_has_atoll_hook(&gemini_cfg);
    // ~/.gemini 目录与 Antigravity 共用，不能仅凭目录存在判定 Gemini CLI 已安装
    let gemini_cli = std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths).any(|dir| {
                dir.join("gemini.cmd").is_file()
                    || dir.join("gemini.exe").is_file()
                    || dir.join("gemini").is_file()
            })
        })
        .unwrap_or(false);
    let gemini_installed =
        gemini_cli || gemini_dir.join("oauth_creds.json").is_file() || gemini_dir.join("tmp").is_dir();

    let windsurf_dir = home.join(".codeium").join("windsurf");
    let windsurf_cfg = windsurf_dir.join("hooks.json");
    let windsurf_hook = file_has_atoll_hook(&windsurf_cfg);

    let opencode_db = home.join(".local/share/opencode/opencode.db");
    let opencode_installed = opencode_db.is_file() || home.join(".config/opencode").is_dir();

    let ag_dir = home.join(".gemini/antigravity");
    let ag_hooks_cfg = home.join(".gemini").join("config").join("hooks.json");
    let ag_hook = file_has_atoll_hook(&ag_hooks_cfg);

    let items = vec![
        AgentHookInfo {
            id: "claude".into(),
            app: "Claude Code".into(),
            installed: claude_dir.is_dir(),
            mode: if claude_hook {
                "cmd_hook".into()
            } else if claude_dir.join("projects").is_dir() {
                "probe".into()
            } else {
                "process".into()
            },
            hook_installed: claude_hook,
            can_install: true,
            config_path: claude_cfg.display().to_string(),
            note: if claude_hook {
                "已接极速 CLI Hook（token 不落盘 + 支持岛内直批）".into()
            } else {
                "优先推荐 CLI Hook（atoll.exe --hook claude，凭据不写进配置）".into()
            },
        },
        AgentHookInfo {
            id: "codex".into(),
            app: "Codex".into(),
            installed: codex_dir.is_dir(),
            mode: if codex_hook {
                "cmd_hook".into()
            } else if codex_dir.join("sessions").is_dir() {
                "probe".into()
            } else {
                "process".into()
            },
            hook_installed: codex_hook,
            can_install: true,
            config_path: codex_cfg.display().to_string(),
            note: if codex_hook {
                "已接极速 CLI Hook（支持状态与审批）".into()
            } else {
                "已支持零配置 JSONL 探针，可一键补齐实时 Hook".into()
            },
        },
        AgentHookInfo {
            id: "cursor".into(),
            app: "Cursor".into(),
            installed: cursor_installed,
            mode: if cursor_hook {
                "cmd_hook".into()
            } else {
                "process".into()
            },
            hook_installed: cursor_hook,
            can_install: true,
            config_path: cursor_cfg.display().to_string(),
            note: if cursor_hook {
                "已接 hooks.json（Shell / MCP / Prompt / Stop）".into()
            } else {
                "可一键写入 ~/.cursor/hooks.json".into()
            },
        },
        AgentHookInfo {
            id: "gemini".into(),
            app: "Gemini".into(),
            installed: gemini_installed,
            mode: if gemini_hook {
                "cmd_hook".into()
            } else if gemini_dir.join("tmp").is_dir() {
                "probe".into()
            } else {
                "process".into()
            },
            hook_installed: gemini_hook,
            can_install: true,
            config_path: gemini_cfg.display().to_string(),
            note: if gemini_hook {
                "已接 Gemini CLI Hooks（BeforeTool / AfterTool / Notification）".into()
            } else {
                "可一键写入 ~/.gemini/settings.json".into()
            },
        },
        AgentHookInfo {
            id: "windsurf".into(),
            app: "Windsurf".into(),
            installed: windsurf_dir.is_dir(),
            mode: if windsurf_hook {
                "cmd_hook".into()
            } else {
                "process".into()
            },
            hook_installed: windsurf_hook,
            can_install: true,
            config_path: windsurf_cfg.display().to_string(),
            note: if windsurf_hook {
                "已接 Cascade Hooks".into()
            } else {
                "可一键写入 ~/.codeium/windsurf/hooks.json".into()
            },
        },
        AgentHookInfo {
            id: "opencode".into(),
            app: "OpenCode".into(),
            installed: opencode_installed,
            mode: if opencode_db.is_file() {
                "probe".into()
            } else {
                "process".into()
            },
            hook_installed: opencode_db.is_file(),
            can_install: false,
            config_path: opencode_db.display().to_string(),
            note: "已内置只读 SQLite 多会话 + 工具探针，免配置开箱即用".into(),
        },
        AgentHookInfo {
            id: "antigravity".into(),
            app: "Antigravity".into(),
            installed: ag_dir.is_dir() || home.join(".gemini/antigravity-cli").is_dir(),
            mode: if ag_hook {
                "cmd_hook".into()
            } else if ag_dir.is_dir() {
                "probe".into()
            } else {
                "process".into()
            },
            hook_installed: ag_hook,
            can_install: true,
            config_path: ag_hooks_cfg.display().to_string(),
            note: if ag_hook {
                "已接 Antigravity 原生 Hook + SQLite 语义探针（Desktop / CLI / IDE 通用）".into()
            } else {
                "已内置 SQLite/Protobuf 语义探针（等审批/等输入/完成），可一键加装原生 Hook".into()
            },
        },
    ];

    AgentHooksStatus {
        port,
        listening: agentbridge::is_listening(),
        items,
    }
}

/// 合并/移除标准 `{ "hooks": { "<Event>": [ { "matcher"?: ..., "hooks": [...] } ] } }` 结构
fn patch_grouped_hooks(
    cfg: &mut Value,
    events: &[(&str, Option<&str>)],
    new_hook: Option<Value>,
) -> Result<(), String> {
    let root = cfg
        .as_object_mut()
        .ok_or_else(|| "配置根节点必须是对象".to_string())?;
    let hooks_val = root
        .entry("hooks".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    let hooks_obj = hooks_val
        .as_object_mut()
        .ok_or_else(|| "hooks 字段不是对象".to_string())?;

    for (ev, matcher) in events {
        let mut kept_groups: Vec<Value> = Vec::new();
        if let Some(arr) = hooks_obj.get(*ev).and_then(|x| x.as_array()) {
            for g in arr {
                if let Some(inner) = g.get("hooks").and_then(|x| x.as_array()) {
                    let keep: Vec<Value> = inner
                        .iter()
                        .filter(|h| !is_atoll_entry(h))
                        .cloned()
                        .collect();
                    if !keep.is_empty() {
                        let mut cloned = g.clone();
                        if let Some(obj) = cloned.as_object_mut() {
                            obj.insert("hooks".into(), Value::Array(keep));
                        }
                        kept_groups.push(cloned);
                    }
                } else if !is_atoll_entry(g) {
                    kept_groups.push(g.clone());
                }
            }
        }
        if let Some(ref item) = new_hook {
            let mut group = Map::new();
            if let Some(m) = matcher {
                group.insert("matcher".into(), Value::String((*m).into()));
            }
            group.insert("hooks".into(), Value::Array(vec![item.clone()]));
            kept_groups.push(Value::Object(group));
        }
        if kept_groups.is_empty() && new_hook.is_none() {
            hooks_obj.remove(*ev);
        } else {
            hooks_obj.insert((*ev).into(), Value::Array(kept_groups));
        }
    }
    Ok(())
}

/// 合并/移除扁平 `{ "version": 1, "hooks": { "<event>": [ { "command": "..." } ] } }`（Cursor / Windsurf）
fn patch_flat_hooks(
    cfg: &mut Value,
    events: &[&str],
    new_entry: Option<Value>,
) -> Result<(), String> {
    let root = cfg
        .as_object_mut()
        .ok_or_else(|| "配置根节点必须是对象".to_string())?;
    if !root.contains_key("version") && new_entry.is_some() {
        root.insert("version".into(), json!(1));
    }
    let hooks_val = root
        .entry("hooks".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    let hooks_obj = hooks_val
        .as_object_mut()
        .ok_or_else(|| "hooks 字段不是对象".to_string())?;

    for ev in events {
        let mut kept: Vec<Value> = hooks_obj
            .get(*ev)
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .filter(|item| !is_atoll_entry(item))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        if let Some(ref item) = new_entry {
            kept.push(item.clone());
        }
        if kept.is_empty() && new_entry.is_none() {
            hooks_obj.remove(*ev);
        } else {
            hooks_obj.insert((*ev).into(), Value::Array(kept));
        }
    }
    Ok(())
}

pub fn install_hook(id: &str) -> Result<String, String> {
    let home = home_dir();
    let exe = self_exe_quoted();

    match id {
        "claude" => {
            let p = home.join(".claude").join("settings.json");
            let mut cfg = read_json_or_empty(&p)?;
            // 极速 CLI Hook：`atoll.exe --hook claude` 直连本机桥接。
            // token 只留在进程内存 / bridge.json，不写进 Claude 配置文件，避免凭据明文暴露。
            let item = json!({
                "type": "command",
                "command": format!("{exe} --hook claude"),
                "timeout": 120
            });
            patch_grouped_hooks(
                &mut cfg,
                &[
                    ("SessionStart", None),
                    ("UserPromptSubmit", None),
                    ("PreToolUse", Some("*")),
                    ("PostToolUse", Some("*")),
                    ("PostToolUseFailure", Some("*")),
                    ("PermissionRequest", Some("*")),
                    ("SubagentStart", None),
                    ("SubagentStop", None),
                    ("PreCompact", None),
                    ("Notification", None),
                    ("Stop", None),
                    ("SessionEnd", None),
                ],
                Some(item),
            )?;
            write_json_atomic(&p, &cfg)?;
            Ok("已写入 Claude Code 极速 CLI Hook（重开会话生效）".into())
        }
        "codex" => {
            let p = home.join(".codex").join("hooks.json");
            let mut cfg = read_json_or_empty(&p)?;
            let item = json!({
                "type": "command",
                "command": format!("{exe} --hook codex"),
                "timeout": 120
            });
            patch_grouped_hooks(
                &mut cfg,
                &[
                    ("SessionStart", None),
                    ("PreToolUse", Some("*")),
                    ("PermissionRequest", Some("*")),
                    ("Stop", None),
                ],
                Some(item),
            )?;
            write_json_atomic(&p, &cfg)?;
            Ok("已写入 Codex CLI Hook（重开 Codex 生效）".into())
        }
        "cursor" => {
            let p = home.join(".cursor").join("hooks.json");
            let mut cfg = read_json_or_empty(&p)?;
            let item = json!({ "command": format!("{exe} --hook cursor") });
            patch_flat_hooks(
                &mut cfg,
                &[
                    "beforeSubmitPrompt",
                    "beforeShellExecution",
                    "beforeMCPExecution",
                    "afterFileEdit",
                    "stop",
                ],
                Some(item),
            )?;
            write_json_atomic(&p, &cfg)?;
            Ok("已写入 Cursor hooks.json（重启 Cursor 生效）".into())
        }
        "gemini" => {
            let p = home.join(".gemini").join("settings.json");
            let mut cfg = read_json_or_empty(&p)?;
            let item = json!({
                "name": "atoll-status",
                "type": "command",
                "command": format!("{exe} --hook gemini")
            });
            patch_grouped_hooks(
                &mut cfg,
                &[
                    ("BeforeTool", Some("*")),
                    ("AfterTool", Some("*")),
                    ("Notification", Some("*")),
                ],
                Some(item),
            )?;
            write_json_atomic(&p, &cfg)?;
            Ok("已写入 Gemini CLI Hook（重开生效）".into())
        }
        "windsurf" => {
            let p = home.join(".codeium").join("windsurf").join("hooks.json");
            let mut cfg = read_json_or_empty(&p)?;
            let item = json!({ "command": format!("{exe} --hook windsurf") });
            patch_flat_hooks(
                &mut cfg,
                &[
                    "pre_run_command",
                    "pre_write_code",
                    "post_write_code",
                    "pre_mcp_tool_use",
                ],
                Some(item),
            )?;
            write_json_atomic(&p, &cfg)?;
            Ok("已写入 Windsurf Cascade Hook（重启生效）".into())
        }
        "antigravity" => {
            // Antigravity Desktop / CLI (agy) / IDE 共享 ~/.gemini/config/hooks.json
            // 顶层按命名 Hook 定义管理，仅维护 "atoll-antigravity" 条目，不破坏用户其它 Hook
            let p = home.join(".gemini").join("config").join("hooks.json");
            let mut cfg = read_json_or_empty(&p)?;
            let root = cfg
                .as_object_mut()
                .ok_or_else(|| "Antigravity hooks.json 根节点必须是对象".to_string())?;
            let handler = json!({
                "type": "command",
                "command": format!("{exe} --hook antigravity"),
                "timeout": 5
            });
            let def = json!({
                "enabled": true,
                "SessionStart": [handler.clone()],
                "PreInvocation": [handler.clone()],
                "PreToolUse": [{ "matcher": "*", "hooks": [handler.clone()] }],
                "PostToolUse": [{ "matcher": "*", "hooks": [handler.clone()] }],
                "Stop": [handler]
            });
            root.insert("atoll-antigravity".into(), def);
            write_json_atomic(&p, &cfg)?;
            Ok("已写入 Antigravity 原生 Hook（Desktop / CLI / IDE 通用）".into())
        }
        _ => Err(format!("不支持自动安装：{id}")),
    }
}

pub fn uninstall_hook(id: &str) -> Result<String, String> {
    let home = home_dir();
    match id {
        "claude" => {
            let p = home.join(".claude").join("settings.json");
            if !p.is_file() {
                return Ok("未发现配置文件".into());
            }
            let mut cfg = read_json_or_empty(&p)?;
            patch_grouped_hooks(
                &mut cfg,
                &[
                    ("SessionStart", None),
                    ("UserPromptSubmit", None),
                    ("PreToolUse", None),
                    ("PostToolUse", None),
                    ("PostToolUseFailure", None),
                    ("PermissionRequest", None),
                    ("SubagentStart", None),
                    ("SubagentStop", None),
                    ("PreCompact", None),
                    ("Notification", None),
                    ("Stop", None),
                    ("SessionEnd", None),
                ],
                None,
            )?;
            write_json_atomic(&p, &cfg)?;
            Ok("已移除 Claude Code 的 Atoll Hook".into())
        }
        "codex" => {
            let p = home.join(".codex").join("hooks.json");
            if !p.is_file() {
                return Ok("未发现配置文件".into());
            }
            let mut cfg = read_json_or_empty(&p)?;
            patch_grouped_hooks(
                &mut cfg,
                &[
                    ("SessionStart", None),
                    ("PreToolUse", None),
                    ("PermissionRequest", None),
                    ("Stop", None),
                ],
                None,
            )?;
            write_json_atomic(&p, &cfg)?;
            Ok("已移除 Codex CLI 的 Atoll Hook".into())
        }
        "cursor" => {
            let p = home.join(".cursor").join("hooks.json");
            if !p.is_file() {
                return Ok("未发现配置文件".into());
            }
            let mut cfg = read_json_or_empty(&p)?;
            patch_flat_hooks(
                &mut cfg,
                &[
                    "beforeSubmitPrompt",
                    "beforeShellExecution",
                    "beforeMCPExecution",
                    "afterFileEdit",
                    "stop",
                ],
                None,
            )?;
            write_json_atomic(&p, &cfg)?;
            Ok("已移除 Cursor 的 Atoll Hook".into())
        }
        "gemini" => {
            let p = home.join(".gemini").join("settings.json");
            if !p.is_file() {
                return Ok("未发现配置文件".into());
            }
            let mut cfg = read_json_or_empty(&p)?;
            patch_grouped_hooks(
                &mut cfg,
                &[("BeforeTool", None), ("AfterTool", None), ("Notification", None)],
                None,
            )?;
            write_json_atomic(&p, &cfg)?;
            Ok("已移除 Gemini CLI 的 Atoll Hook".into())
        }
        "windsurf" => {
            let p = home.join(".codeium").join("windsurf").join("hooks.json");
            if !p.is_file() {
                return Ok("未发现配置文件".into());
            }
            let mut cfg = read_json_or_empty(&p)?;
            patch_flat_hooks(
                &mut cfg,
                &[
                    "pre_run_command",
                    "pre_write_code",
                    "post_write_code",
                    "pre_mcp_tool_use",
                ],
                None,
            )?;
            write_json_atomic(&p, &cfg)?;
            Ok("已移除 Windsurf 的 Atoll Hook".into())
        }
        "antigravity" => {
            let p = home.join(".gemini").join("config").join("hooks.json");
            if !p.is_file() {
                return Ok("未发现配置文件".into());
            }
            let mut cfg = read_json_or_empty(&p)?;
            if let Some(root) = cfg.as_object_mut() {
                root.remove("atoll-antigravity");
            }
            write_json_atomic(&p, &cfg)?;
            Ok("已移除 Antigravity 的 Atoll Hook".into())
        }
        _ => Err(format!("不支持卸载：{id}")),
    }
}

/// 发出一条联通自测信号，让用户立刻在长条与面板看到反馈
pub fn send_test_signal(app_name: &str) -> String {
    let app = if app_name.trim().is_empty() {
        "Claude Code"
    } else {
        app_name.trim()
    };
    let now = crate::engine::clock::unix_ms();
    agent_store::upsert_session(SessionRecord {
        app: app.to_string(),
        session_id: "atoll-test".into(),
        state: "wait_input".into(),
        text: "联通自测 · 等你确认（20 秒后自动消失）".into(),
        tool_name: Some("Bash".into()),
        tool_preview: Some("echo 'Atoll Agent Bridge OK'".into()),
        cwd: None,
        project: Some("Atoll".into()),
        branch: Some("main".into()),
        subagent_count: 0,
        started_at: Some(now),
        duration_ms: None,
        pid: None,
        icon_hint: None,
        need_id: format!("test:{app}:{now}"),
        approval_id: None,
        danger: false,
        source: "signal".into(),
        updated_at: now,
        ttl_secs: 20,
    });
    format!("已向岛发送 {app} 测试信号（20 秒自动过期）")
}

/// 统一管理状态：「已添加」= `agent_registry::list()`（agents/*.json 单一清单）；
/// 「本机发现」= 内置模板库 + hooks_status 里本机实际装了但未添加的，供一键添加。
///
/// 旧 `added_cfg` 仅保留签名兼容：注册目录才是唯一事实来源，不再靠配置名单拼列表。
pub fn manage_state(added_cfg: &[String], hidden: &[String]) -> AgentManageState {
    let base = hooks_status();
    let is_hidden = |app: &str| hidden.iter().any(|h| h.eq_ignore_ascii_case(app));
    let _ = added_cfg; // 见上文说明：注册目录为准，配置名单不再参与拼装

    let mut added: Vec<ManagedAgent> = Vec::new();
    let mut discovered: Vec<DiscoveredAgent> = Vec::new();
    let mut seen_apps: Vec<String> = Vec::new();

    // 1. 注册表落盘的 Agent = 唯一「已添加」清单（含用户手动添加 / 从发现添加的豆包、Muse 等）
    for entry in registry::list() {
        let sp = &entry.spec;
        if is_hidden(&sp.app) {
            continue;
        }
        seen_apps.push(sp.app.to_ascii_lowercase());
        let mut caps = Vec::new();
        if sp
            .uia
            .as_ref()
            .map(|u| !u.busy_buttons.is_empty() || !u.wait_buttons.is_empty())
            .unwrap_or(false)
        {
            caps.push("窗口感知");
        }
        if sp
            .watch
            .as_ref()
            .map(|w| !w.paths.is_empty())
            .unwrap_or(false)
        {
            caps.push("文件监控");
        }
        if sp
            .probes
            .as_ref()
            .map(|p| p.io_stream.is_some())
            .unwrap_or(false)
        {
            caps.push("I/O 流式");
        }
        let hook_info = base
            .items
            .iter()
            .find(|it| it.app.eq_ignore_ascii_case(&sp.app));
        let (kind, mode_label) = if let Some(hi) = hook_info {
            if hi.hook_installed && hi.can_install {
                ("hook".to_string(), "极速 CLI Hook".to_string())
            } else if hi.mode == "probe" {
                ("probe".to_string(), "本地只读探针".to_string())
            } else if !caps.is_empty() {
                ("adapter".to_string(), caps.join(" + "))
            } else if hi.can_install {
                ("hook".to_string(), "待装 Hook".to_string())
            } else {
                ("adapter".to_string(), "进程窗口".to_string())
            }
        } else if caps.is_empty() {
            if sp.process.trim().is_empty() {
                ("adapter".to_string(), "桥接信号".to_string())
            } else {
                ("adapter".to_string(), "进程窗口".to_string())
            }
        } else {
            ("adapter".to_string(), caps.join(" + "))
        };
        added.push(ManagedAgent {
            id: if !sp.id.trim().is_empty() {
                sp.id.clone()
            } else if let Some(hi) = hook_info {
                hi.id.clone()
            } else {
                format!("adapter:{}", sp.app)
            },
            app: sp.app.clone(),
            kind,
            mode_label,
            note: sp.notes.clone().unwrap_or_else(|| {
                if sp.process.is_empty() {
                    "自定义适配器".into()
                } else {
                    format!("进程 {}", sp.process)
                }
            }),
            can_edit: true,
            spec: Some(sp.clone()),
        });
    }

    // 2. Coding Agents：本机检测到但未添加 → discovered（Hook 装好后状态由 Hook 上报）
    for it in base.items {
        let low = it.app.to_ascii_lowercase();
        if seen_apps.contains(&low) {
            continue;
        }
        if it.installed {
            let mode_label = if it.can_install {
                "极速 CLI Hook"
            } else {
                "本地只读探针"
            };
            discovered.push(DiscoveredAgent {
                id: it.id,
                app: it.app,
                mode_label: mode_label.into(),
                note: it.note,
            });
        }
    }

    // 3. GUI 桌面端模板（豆包 / Muse）：仅当本机检测到安装且尚未加入 added 时出现在 discovered
    let la = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| "C:\\Program Files".into());
    let doubao_installed = PathBuf::from(&la).join("Doubao").is_dir();
    if doubao_installed && !seen_apps.contains(&"豆包".to_string()) {
        discovered.push(DiscoveredAgent {
            id: "doubao".into(),
            app: "豆包".into(),
            mode_label: "窗口感知 + I/O 流式".into(),
            note: "自动识别停止生成按钮与进程树流式脉冲".into(),
        });
    }
    let muse_installed = PathBuf::from(&pf)
        .join("WindowsApps")
        .join("Facebook.Muse_8xx8rvfyw5nnt")
        .is_dir()
        || PathBuf::from(&la).join("Packages").read_dir().ok().map(|rd| {
            rd.flatten().any(|e| {
                e.file_name()
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .contains("muse")
            })
        }).unwrap_or(false);
    if muse_installed && !seen_apps.contains(&"muse".to_string()) {
        discovered.push(DiscoveredAgent {
            id: "muse".into(),
            app: "Muse".into(),
            mode_label: "窗口感知 + I/O 流式".into(),
            note: "穿透 ApplicationFrameHost 识别生成中按钮与流式脉冲".into(),
        });
    }

    // 4. 其它常见 AI IDE（Kiro / Trae / Trae CN）：仅本机检测到安装且未添加时出现在 discovered
    let appdata = std::env::var("APPDATA").unwrap_or_default();
    let kiro_installed = PathBuf::from(&la).join("Programs\\Kiro\\Kiro.exe").is_file()
        || PathBuf::from(&appdata).join("Kiro").is_dir();
    if kiro_installed && !seen_apps.contains(&"kiro".to_string()) {
        discovered.push(DiscoveredAgent {
            id: "kiro".into(),
            app: "Kiro".into(),
            mode_label: "进程感知 + 积分额度".into(),
            note: "自动读取 Kiro 进程状态与本地 OAuth 积分".into(),
        });
    }
    let trae_installed = PathBuf::from(&la).join("Programs\\Trae\\Trae.exe").is_file()
        || PathBuf::from(&appdata).join("Trae").is_dir();
    if trae_installed && !seen_apps.contains(&"trae".to_string()) {
        discovered.push(DiscoveredAgent {
            id: "trae".into(),
            app: "Trae".into(),
            mode_label: "进程感知 + 月度额度".into(),
            note: "自动感知运行态，可在额度页连接账号读取月度积分".into(),
        });
    }
    let trae_cn_installed = PathBuf::from(&la).join("Programs\\Trae CN\\Trae CN.exe").is_file()
        || PathBuf::from(&appdata).join("Trae CN").is_dir();
    if trae_cn_installed && !seen_apps.contains(&"trae cn".to_string()) {
        discovered.push(DiscoveredAgent {
            id: "trae_cn".into(),
            app: "Trae CN".into(),
            mode_label: "进程感知 + 月度额度".into(),
            note: "自动感知运行态，可在额度页连接账号读取月度积分".into(),
        });
    }

    AgentManageState {
        port: base.port,
        listening: base.listening,
        added,
        discovered,
    }
}

/// 一键添加「发现」里的某个 Agent：统一落盘注册表 `agents/<id>.json`（单一事实来源），
/// 支持 CLI Hook 的同步写入对应 Hook。
pub fn add_discovered(id: &str) -> Result<(String, String), String> {
    let tpl = registry::template_for(id)
        .ok_or_else(|| format!("未知发现项：{id}"))?;
    let app = tpl.app.clone();
    match id {
        "claude" | "codex" | "cursor" | "gemini" | "windsurf" => {
            let hook_msg = install_hook(id)?;
            registry::save(tpl)?;
            Ok((app, hook_msg))
        }
        "opencode" => {
            registry::save(tpl)?;
            Ok((app, "已添加 OpenCode（启用本地只读探针）".into()))
        }
        "antigravity" => {
            registry::save(tpl)?;
            Ok((app, "已添加 Antigravity（启用本地只读探针）".into()))
        }
        "kiro" | "trae" | "trae_cn" | "doubao" | "muse" => {
            let msg = registry::save(tpl)?;
            Ok((app, msg))
        }
        _ => Err(format!("未知发现项：{id}")),
    }
}

/// 统一移除任意 Agent：卸 Hook + 真删注册表文件（agents/<id>.json）+ 清理全部活跃会话。
///
/// 注册表文件找不到时返回 Err（内置模板不落盘，本就无文件可删）；Hook-only Agent
/// 没有文件，删除文件这步的 Err 忽略，保证卸 Hook 与会话清理照常进行。
pub fn remove_agent(id: &str, app: &str) -> Result<String, String> {
    let mut notes = Vec::new();
    if matches!(id, "claude" | "codex" | "cursor" | "gemini" | "windsurf") {
        if let Ok(m) = uninstall_hook(id) {
            notes.push(m);
        }
    }
    // 真删 agents/<id>.json；删完重启不再自动冒出。
    if let Ok(m) = registry::remove(app) {
        notes.push(m);
    }
    // 清理该 App 所有活跃会话（不只 default / atoll-test，避免残留旧会话回岛）。
    let now = crate::engine::clock::unix_ms();
    for rec in agent_store::snapshot_sessions(now) {
        if rec.app.eq_ignore_ascii_case(app) {
            agent_store::end_session(&rec.app, &rec.session_id);
        }
    }
    if notes.is_empty() {
        Ok(format!("已移除 {app}"))
    } else {
        Ok(notes.join("；"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grouped_hook_merge_preserves_user_hooks_and_uninstalls_cleanly() {
        let mut cfg = json!({
            "hooks": {
                "PreToolUse": [
                    {
                        "matcher": "Bash",
                        "hooks": [{ "type": "command", "command": "my-custom-lint.sh" }]
                    }
                ]
            }
        });
        let atoll_item = json!({ "type": "http", "url": "http://127.0.0.1:17850/hook/claude" });
        patch_grouped_hooks(&mut cfg, &[("PreToolUse", Some("*"))], Some(atoll_item)).unwrap();
        let arr = cfg["hooks"]["PreToolUse"].as_array().unwrap();
        assert_eq!(arr.len(), 2, "用户原有 Hook 与 Atoll Hook 共存");

        // 卸载后用户原有 Hook 仍完整保留
        patch_grouped_hooks(&mut cfg, &[("PreToolUse", None)], None).unwrap();
        let arr2 = cfg["hooks"]["PreToolUse"].as_array().unwrap();
        assert_eq!(arr2.len(), 1);
        assert!(arr2[0].to_string().contains("my-custom-lint.sh"));
    }

    #[test]
    fn add_discovered_unknown_id_errors() {
        assert!(add_discovered("not-a-real-agent").is_err());
    }

    #[test]
    fn mask_token_masks_query_token_keeps_rest() {
        let raw = r#"{"url":"http://127.0.0.1:17850/hook/claude?token=abcdef123456&x=1"}"#;
        let masked = mask_token_in_urls(raw);
        assert!(masked.contains("token=***"));
        assert!(!masked.contains("abcdef123456"));
        assert!(masked.contains("x=1"));
    }

    #[test]
    fn mask_token_masks_ampersand_token_too() {
        let raw = "http://127.0.0.1:1/hook?a=1&token=secret999&b=2";
        let masked = mask_token_in_urls(raw);
        assert!(masked.contains("token=***"));
        assert!(!masked.contains("secret999"));
        assert!(masked.contains("b=2"));
    }

    #[test]
    fn mask_token_leaves_plain_text_without_token() {
        let raw = r#"{"command": "my-custom-lint.sh"}"#;
        assert_eq!(mask_token_in_urls(raw), raw);
    }

    #[test]
    fn backup_file_writes_masked_copy() {
        let dir = std::env::temp_dir().join(format!("atoll-backup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("settings.json");
        std::fs::write(
            &p,
            r#"{"url":"http://127.0.0.1:17850/hook/claude?token=leaked-token-123"}"#,
        )
        .unwrap();
        backup_file(&p);
        let bak = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .find(|e| e.file_name().to_string_lossy().contains(".atoll-bak."))
            .expect("备份文件必须生成");
        let text = std::fs::read_to_string(bak.path()).unwrap();
        assert!(text.contains("token=***"));
        assert!(!text.contains("leaked-token-123"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gui_template_add_writes_registry_file_and_remove_clears_sessions() {
        let dir = std::env::temp_dir().join(format!("atoll-install-reg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        registry::set_dir(Some(&dir));

        // 从「发现」添加豆包：注册表落盘 agents/doubao.json
        let (app, _msg) = add_discovered("doubao").expect("内置豆包模板必须可添加");
        assert_eq!(app, "豆包");
        let entries = registry::list();
        assert!(
            entries.iter().any(|e| e.spec.app == "豆包"),
            "添加后注册表必须有豆包条目"
        );

        // 造一条活跃会话，移除后必须清理干净
        agent_store::upsert_session(SessionRecord {
            app: app.clone(),
            session_id: "default".into(),
            state: "run".into(),
            text: "移除前会话".into(),
            tool_name: None,
            tool_preview: None,
            cwd: None,
            project: None,
            branch: None,
            subagent_count: 0,
            started_at: Some(crate::engine::clock::unix_ms() - 1_000),
            duration_ms: None,
            pid: None,
            icon_hint: None,
            need_id: "rm1".into(),
            approval_id: None,
            danger: false,
            source: "hook".into(),
            updated_at: crate::engine::clock::unix_ms(),
            ttl_secs: 60,
        });

        remove_agent("doubao", &app).expect("移除必须成功");
        assert!(
            !dir.join("doubao.json").exists(),
            "移除必须真删 agents/doubao.json"
        );
        let remaining = agent_store::snapshot_sessions(crate::engine::clock::unix_ms());
        assert!(
            !remaining.iter().any(|r| r.app.eq_ignore_ascii_case(&app)),
            "移除后该 App 不得残留活跃会话"
        );

        registry::set_dir(None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn manage_state_discovered_excludes_already_added() {
        let dir = std::env::temp_dir().join(format!("atoll-install-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        registry::set_dir(Some(&dir));

        // 先把豆包模板落盘为「已添加」
        let tpl = registry::template_for("doubao").expect("豆包模板存在");
        registry::save(tpl).expect("保存模板成功");

        let state = manage_state(&[], &[]);
        assert!(
            state.added.iter().any(|a| a.app == "豆包"),
            "已落盘的豆包必须出现在 added"
        );
        assert!(
            !state.discovered.iter().any(|d| d.app == "豆包"),
            "已添加的豆包不得重复出现在 discovered"
        );

        registry::set_dir(None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
