// 「设置 → Agent 接入」后端：自动探测本机 Agent + 安全合并安装/卸载 Hook + 联通自测
//
// 安全原则：
//   · 写任何配置文件前先备份 `<file>.atoll-bak.<时间戳>`；
//   · 只增删带 Atoll 标记（127.0.0.1:<port>/hook/ 或 --hook 或 atoll-hook.ps1）的条目，
//     绝不破坏用户已有的其它 Hook；
//   · Claude Code 优先写入原生 `type: "http"` Hook（零进程启动、<5ms 延迟）；
//   · Cursor / Codex / Gemini CLI / Windsurf 写入 `atoll.exe --hook <agent>`（零 PowerShell 冷启动）。

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::modules::agent_store::{self, SessionRecord};
use crate::modules::agentbridge;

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

fn backup_file(p: &Path) {
    if p.is_file() {
        let ts = crate::engine::clock::unix_ms() / 1000;
        let bak = PathBuf::from(format!("{}.atoll-bak.{ts}", p.display()));
        let _ = std::fs::copy(p, bak);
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

    let windsurf_dir = home.join(".codeium").join("windsurf");
    let windsurf_cfg = windsurf_dir.join("hooks.json");
    let windsurf_hook = file_has_atoll_hook(&windsurf_cfg);

    let opencode_db = home.join(".local/share/opencode/opencode.db");
    let opencode_installed = opencode_db.is_file() || home.join(".config/opencode").is_dir();

    let ag_dir = home.join(".gemini/antigravity");

    let items = vec![
        AgentHookInfo {
            id: "claude".into(),
            app: "Claude Code".into(),
            installed: claude_dir.is_dir(),
            mode: if claude_hook {
                "http_hook".into()
            } else if claude_dir.join("projects").is_dir() {
                "probe".into()
            } else {
                "process".into()
            },
            hook_installed: claude_hook,
            can_install: true,
            config_path: claude_cfg.display().to_string(),
            note: if claude_hook {
                "原生 HTTP Hook（零进程开销 + 支持岛内直批）".into()
            } else {
                "支持原生 HTTP Hook 一键接入（零延迟）".into()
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
            installed: gemini_dir.is_dir(),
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
            installed: ag_dir.is_dir(),
            mode: if ag_dir.is_dir() {
                "probe".into()
            } else {
                "process".into()
            },
            hook_installed: ag_dir.is_dir(),
            can_install: false,
            config_path: ag_dir.display().to_string(),
            note: "已内置会话库与日志写入探针，免配置开箱即用".into(),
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
    let port = agentbridge::current_port();
    let exe = self_exe_quoted();

    match id {
        "claude" => {
            let p = home.join(".claude").join("settings.json");
            let mut cfg = read_json_or_empty(&p)?;
            let item = json!({
                "type": "http",
                "url": format!("http://127.0.0.1:{port}/hook/claude"),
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
            Ok("已写入 Claude Code 原生 HTTP Hook（重开会话生效）".into())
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
        need_id: format!("test:{app}:{now}"),
        approval_id: None,
        danger: false,
        source: "signal".into(),
        updated_at: now,
        ttl_secs: 20,
    });
    format!("已向岛发送 {app} 测试信号（20 秒自动过期）")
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
}
