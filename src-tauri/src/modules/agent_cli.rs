//! Atoll 自检 / 诊断 CLI 子命令（契约 §2.5）。
//!
//! 设计约束：
//!   · 本模块在 `main.rs` 的单实例检查**之前**短路执行：不初始化 GUI、不抢互斥锁、
//!     不拉任何后台模块线程；外部 AI（Claude Code / Codex / OpenCode …）靠这里拿到眼睛和自检工具。
//!   · 正常结果一律 **纯 JSON 写到 stdout**（外部程序要解析）；错误信息只走 stderr，退出码 2。
//!   · `--signal` / `--hook` 继续复用 `agentbridge` 既有的 stdin 转发 + 自动带 token 能力，
//!     Atoll 没开时毫秒级静默退出 0，绝不卡住 Agent。
//!
//! 子命令：
//!   `--signal`              读 stdin JSON → 转发到本机 `/signal`（带 token）
//!   `--hook <agent>`        读 stdin JSON → 转发到原生 Hook 路由（claude/codex/cursor/…）
//!   `--doctor`              自检：bridge 端口 / 监听 / 鉴权、已加载 Agent、图标命中来源、探针层耗时与错误
//!   `--inspect <process>`   侦察进程树 / 可见窗口（含 UWP 宿主标记）/ UIA 控件 / 实时 I/O / 图标
//!   `--test-agent <id>`     连续采样 3 秒，输出各探针层命中详情与最终裁决状态
//!   `--help`                列出全部子命令（JSON）

use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::modules::agent_adapters::{self, AgentAdapterSpec};
use crate::modules::agent_registry;

/// CLI 入口：命中已知子命令返回退出码；未命中返回 `None`，交回正常 GUI 启动流程。
pub fn maybe_run_cli() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        return None;
    }
    match args[0].as_str() {
        // 既有极速转发能力保留：内部读 bridge.json 的 port + token，Atoll 未开静默 exit 0
        "--signal" | "--hook" => crate::modules::agentbridge::maybe_run_cli_hook(),
        "--doctor" => Some(run_doctor()),
        "--inspect" => Some(run_inspect(args.get(1).map(|s| s.as_str()))),
        "--test-agent" => Some(run_test_agent(args.get(1).map(|s| s.as_str()))),
        "--help" | "-h" | "--usage" => {
            emit(&help_json());
            Some(0)
        }
        _ => None,
    }
}

// ── 输出 / 错误辅助 ────────────────────────────────────────────────────────

/// 正常结果：纯 JSON 写到 stdout，便于外部 AI 程序化解析。
fn emit(v: &Value) {
    println!("{v}");
}

/// 错误：只走 stderr，退出码 2（与成功路径的 stdout JSON 严格隔离）。
fn fail(msg: &str) -> i32 {
    eprintln!("{msg}");
    2
}

// ── 共享小工具 ──────────────────────────────────────────────────────────────

/// 按注册表 id / 显示名解析 Agent 规格；注册表未命中时兜底读旧适配器目录（迁移完成前兼容）。
fn resolve_spec(app_or_id: &str) -> Result<AgentAdapterSpec, String> {
    if let Some(entry) = agent_registry::get(app_or_id) {
        return Ok(entry.spec);
    }
    agent_adapters::load_all()
        .into_iter()
        .find(|a| a.spec.app.eq_ignore_ascii_case(app_or_id))
        .map(|a| a.spec)
        .ok_or_else(|| format!("未找到 Agent：{app_or_id}"))
}

/// 用规格拼图标引擎请求（契约 §2.4 `IconRequest`）。
fn icon_request(spec: &AgentAdapterSpec) -> crate::engine::icon::IconRequest {
    crate::engine::icon::IconRequest {
        app: spec.app.clone(),
        process_keys: spec.process_keys(),
        desktop: spec.desktop,
        exe: spec.icon.as_ref().and_then(|i| i.exe.clone()),
        package_family: spec.package_family.clone(),
        icon_path: spec.icon.as_ref().and_then(|i| i.path.clone()),
        icon_data_url: spec.icon.as_ref().and_then(|i| i.data_url.clone()),
        pid: None,
    }
}

/// 图标命中情况：先走内存缓存（快），未命中再同步真抽；返回命中标记 / 来源 / 缓存版本号。
fn icon_info(spec: &AgentAdapterSpec) -> Value {
    let req = icon_request(spec);
    match crate::engine::icon::resolve_cached(&req).or_else(|| crate::engine::icon::resolve(&req)) {
        Some(r) => json!({ "hit": true, "source": r.source, "rev": r.rev }),
        None => json!({ "hit": false, "source": Value::Null, "rev": Value::Null }),
    }
}

/// 探测本机 bridge 端口是否可达（300ms 快速建连，Atoll 没开时立即判定 false）。
fn bridge_reachable(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_ok()
}

// ── 子命令实现 ──────────────────────────────────────────────────────────────

/// `--doctor`：桥接连通性 + 已加载 Agent 清单 + 图标命中 + 各探针层诊断。
fn run_doctor() -> i32 {
    let port = crate::modules::agentbridge::current_port();
    let auth_ready = crate::modules::agentbridge::current_token().is_some();
    let reachable = bridge_reachable(port);
    // CLI 短路进程与 GUI 进程独立，以真实端口连通性反映监听状态
    let listening = crate::modules::agentbridge::is_listening() || reachable;

    let mut errors: Vec<String> = Vec::new();
    if !reachable {
        errors.push(format!("bridge 端口 {port} 不可达（Atoll 未运行或端口被占用）"));
    }
    if reachable && !auth_ready {
        errors.push("bridge 可达但鉴权 token 缺失（bridge.json 读取失败）".into());
    }

    let agents = agent_registry::list()
        .into_iter()
        .map(|entry| {
            let spec = entry.spec;
            let diagnostics = agent_adapters::diagnostics(&spec);
            let stable_id = if spec.id.trim().is_empty() {
                spec.app.clone()
            } else {
                spec.id.clone()
            };
            json!({
                "id": stable_id,
                "file_path": entry.file_path,
                "app": spec.app,
                "process": spec.process,
                "icon": icon_info(&spec),
                "diagnostics": diagnostics,
            })
        })
        .collect::<Vec<_>>();

    let report = json!({
        "ok": errors.is_empty(),
        "bridge": {
            "port": port,
            "listening": listening,
            "auth_ready": auth_ready,
            "reachable": reachable,
        },
        "agents": agents,
        "errors": errors,
    });
    emit(&report);
    0
}

/// `--inspect <process>`：进程树 / 可见窗口 / UIA 控件 / 实时 I/O / 图标抽取报告。
fn run_inspect(arg: Option<&str>) -> i32 {
    let Some(key) = arg.filter(|s| !s.trim().is_empty()) else {
        return fail("缺少进程名：--inspect <process>");
    };
    let report = agent_adapters::inspect_process(key.trim());
    emit(&serde_json::to_value(&report).unwrap_or(Value::Null));
    0
}

/// `--test-agent <id>`：连续采样 3 秒，输出各探针层命中详情与最终裁决状态。
fn run_test_agent(arg: Option<&str>) -> i32 {
    let Some(id) = arg.filter(|s| !s.trim().is_empty()) else {
        return fail("缺少 Agent id：--test-agent <id>");
    };
    let spec = match resolve_spec(id.trim()) {
        Ok(s) => s,
        Err(e) => return fail(&e),
    };

    // 3 秒采样窗口：每 500ms 取一次诊断快照；最后一帧诊断 + probe_adapter 裁决作为结论。
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut samples: Vec<Value> = Vec::new();
    let mut last_diag: Option<Value> = None;
    while Instant::now() < deadline {
        let diag = agent_adapters::diagnostics(&spec);
        let diag_json = serde_json::to_value(&diag).unwrap_or(Value::Null);
        last_diag = Some(diag_json.clone());
        samples.push(diag_json);
        if Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(500));
        }
    }

    let now_ms = crate::engine::clock::unix_ms();
    let verdict = agent_adapters::probe_adapter(&spec, now_ms);
    let report = json!({
        "ok": true,
        "agent": { "id": id, "app": spec.app },
        "duration_secs": 3,
        "samples": samples,
        "last_diagnostics": last_diag.unwrap_or(Value::Null),
        "verdict": match verdict {
            Some(v) => json!({ "state": v.state, "activity": v.activity, "source": v.source }),
            None => Value::Null,
        },
    });
    emit(&report);
    0
}

/// `--help`：子命令清单（JSON，便于外部 AI 自检可用能力）。
fn help_json() -> Value {
    json!({
        "usage": "atoll.exe <command>",
        "commands": [
            {
                "name": "--signal",
                "description": "从 stdin 读状态 JSON，自动带本机 token 转发到 /signal；Atoll 未开时静默退出 0"
            },
            {
                "name": "--hook <agent>",
                "description": "从 stdin 读 JSON 转发到原生 Hook 路由（claude / codex / cursor / gemini / windsurf）"
            },
            {
                "name": "--doctor",
                "description": "自检：bridge 端口 / 监听 / 鉴权、已加载 Agent、图标命中与来源、各探针层耗时与错误"
            },
            {
                "name": "--inspect <process>",
                "description": "侦察进程树、可见窗口（含 UWP 宿主标记）、底部区域 UIA 控件、实时 I/O 采样与图标抽取"
            },
            {
                "name": "--test-agent <id>",
                "description": "连续采样 3 秒，输出各探针层命中详情与最终裁决状态"
            },
            {
                "name": "--help",
                "description": "列出全部子命令"
            }
        ]
    })
}
