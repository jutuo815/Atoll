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
        "--connect" => Some(run_connect(&args[1..])),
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

/// `--connect <name> [--process <proc>] [--title <kw>] [--id <id>] [--exe <path>] [--icon <path>] [--color <#RRGGBB>] [--busy <csv>] [--wait <csv>] [--signal-only]`：
/// 通用极速一键接入（< 1 秒，无需内置预设）：自动匹配运行中窗口 / 通用探针 → 写 `agents/<id>.json` → 热通知 Atoll 刷新设置页与灵动岛。
fn run_connect(args: &[String]) -> i32 {
    let started = Instant::now();
    let mut name: Option<String> = None;
    let mut proc_arg: Option<String> = None;
    let mut title_arg: Option<String> = None;
    let mut id_arg: Option<String> = None;
    let mut exe_arg: Option<String> = None;
    let mut icon_arg: Option<String> = None;
    let mut color_arg: Option<String> = None;
    let mut busy_arg: Option<String> = None;
    let mut wait_arg: Option<String> = None;
    let mut signal_only = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--process" | "-p" if i + 1 < args.len() => {
                proc_arg = Some(args[i + 1].trim().to_string());
                i += 2;
            }
            "--title" | "-t" if i + 1 < args.len() => {
                title_arg = Some(args[i + 1].trim().to_string());
                i += 2;
            }
            "--id" if i + 1 < args.len() => {
                id_arg = Some(args[i + 1].trim().to_string());
                i += 2;
            }
            "--exe" if i + 1 < args.len() => {
                exe_arg = Some(args[i + 1].trim().to_string());
                i += 2;
            }
            "--icon" if i + 1 < args.len() => {
                icon_arg = Some(args[i + 1].trim().to_string());
                i += 2;
            }
            "--color" if i + 1 < args.len() => {
                color_arg = Some(args[i + 1].trim().to_string());
                i += 2;
            }
            "--busy" if i + 1 < args.len() => {
                busy_arg = Some(args[i + 1].trim().to_string());
                i += 2;
            }
            "--wait" if i + 1 < args.len() => {
                wait_arg = Some(args[i + 1].trim().to_string());
                i += 2;
            }
            "--signal-only" | "--signal" => {
                signal_only = true;
                i += 1;
            }
            s if !s.starts_with('-') && name.is_none() => {
                name = Some(s.trim().to_string());
                i += 1;
            }
            _ => i += 1,
        }
    }

    let Some(raw_name) = name.filter(|s| !s.is_empty()) else {
        return fail("缺少 Agent 名称：--connect <name> [--process <proc>] [--signal-only]");
    };

    let split_csv = |s: &str| -> Vec<String> {
        s.split([',', '，'])
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect()
    };

    // 优先沿用已有注册表配置或核心模板；全新 Agent 直接生成通用开箱规格（不依赖预设）
    let mut spec = agent_registry::get(&raw_name)
        .map(|e| e.spec)
        .or_else(|| agent_registry::template_for(&raw_name))
        .unwrap_or_else(|| AgentAdapterSpec {
            id: String::new(),
            app: raw_name.clone(),
            letter: String::new(),
            process: String::new(),
            aliases: Vec::new(),
            desktop: !signal_only,
            enabled: true,
            brand_color: None,
            uwp_host: false,
            package_family: None,
            uia: if signal_only {
                None
            } else {
                Some(agent_adapters::UiaRule {
                    busy_buttons: vec![
                        "停止".into(),
                        "停止生成".into(),
                        "停止回答".into(),
                        "Stop".into(),
                        "Cancel".into(),
                        "取消".into(),
                    ],
                    wait_buttons: vec![
                        "继续生成".into(),
                        "确认".into(),
                        "允许".into(),
                        "Approve".into(),
                        "Continue".into(),
                    ],
                    busy_match: vec!["停止".into(), "Stop".into()],
                    wait_match: vec!["确认".into(), "Approve".into(), "继续生成".into()],
                    busy_automation_ids: Vec::new(),
                    wait_automation_ids: Vec::new(),
                    control_types: vec!["Button".into(), "Custom".into()],
                    region: "bottom".into(),
                    wake_chromium: true,
                    uwp_corewindow: false,
                    busy_when_disabled: false,
                    scan_limit: 400,
                })
            },
            watch: None,
            quota: None,
            icon: None,
            probes: if signal_only {
                None
            } else {
                Some(agent_adapters::Probes {
                    uia: None,
                    io_stream: Some(agent_adapters::IoStreamRule {
                        enabled: true,
                        include_child_processes: true,
                        min_bytes_per_sec: 256,
                        max_bytes_per_sec: 600_000,
                        min_ops_per_sec: 4,
                        enter_secs: 2,
                        exit_secs: 3,
                    }),
                    watch: None,
                    title: Some(agent_adapters::TitleRule {
                        busy_patterns: vec!["思考中".into(), "生成中".into()],
                        wait_patterns: vec!["等待".into()],
                    }),
                })
            },
            notes: Some(if signal_only {
                "通过桥接信号接入".into()
            } else {
                "通用极速接入（支持窗口感知 / IO 流 / 桥接信号）".into()
            }),
        });

    if let Some(id) = id_arg.filter(|s| !s.is_empty()) {
        spec.id = id;
    }
    if let Some(c) = color_arg.filter(|s| !s.is_empty()) {
        spec.brand_color = Some(c);
    }
    if exe_arg.is_some() || icon_arg.is_some() {
        let mut ic = spec.icon.unwrap_or(agent_adapters::IconRule {
            path: None,
            data_url: None,
            exe: None,
        });
        if let Some(e) = exe_arg.filter(|s| !s.is_empty()) {
            ic.exe = Some(e);
        }
        if let Some(p) = icon_arg.filter(|s| !s.is_empty()) {
            if p.starts_with("data:") {
                ic.data_url = Some(p);
            } else {
                ic.path = Some(p);
            }
        }
        spec.icon = Some(ic);
    }

    // 毫秒级扫描运行中窗口：自动发现桌面进程或浏览器标签（无需内置预设）
    let low = raw_name.to_ascii_lowercase();
    let mut detected = if signal_only { "signal_only" } else { "generic" };
    if signal_only {
        spec.desktop = false;
        spec.process.clear();
        spec.uia = None;
        spec.probes = None;
        spec.notes = Some("通过桥接信号接入".into());
    } else if let Some(p) = proc_arg.filter(|s| !s.is_empty()) {
        spec.process = p;
        detected = "explicit_process";
    } else {
        let running = agent_adapters::list_running_apps();
        if let Some(hit) = running.iter().find(|r| {
            let rp = r.process.to_ascii_lowercase();
            rp == low
                || (!spec.process.is_empty() && rp == spec.process.to_ascii_lowercase())
                || rp.contains(&low)
        }) {
            spec.process = hit.process.clone();
            detected = "running_process";
        } else if let Some(hit) = running
            .iter()
            .find(|r| r.title.to_ascii_lowercase().contains(&low))
        {
            detected = "browser_window";
            spec.notes = Some(format!(
                "在 {} 窗口检测到 {}（支持 Web Bridge / 桥接信号 / 桌面端）",
                hit.process, spec.app
            ));
        } else if spec.process.is_empty() && raw_name.is_ascii() {
            spec.process = low.replace(' ', "-");
        }
    }

    if let Some(b) = busy_arg.filter(|s| !s.is_empty()) {
        let words = split_csv(&b);
        if !words.is_empty() {
            let mut u = spec.uia.unwrap_or_default();
            u.busy_buttons = words.clone();
            u.busy_match = words;
            spec.uia = Some(u);
        }
    }
    if let Some(w) = wait_arg.filter(|s| !s.is_empty()) {
        let words = split_csv(&w);
        if !words.is_empty() {
            let mut u = spec.uia.unwrap_or_default();
            u.wait_buttons = words.clone();
            u.wait_match = words;
            spec.uia = Some(u);
        }
    }
    if let Some(kw) = title_arg.filter(|s| !s.is_empty()) {
        let mut probes = spec.probes.unwrap_or_default();
        let mut t = probes.title.unwrap_or_default();
        if !t.busy_patterns.iter().any(|x| x == &kw) {
            t.busy_patterns.push(kw);
        }
        probes.title = Some(t);
        spec.probes = Some(probes);
    }

    let app_name = spec.app.clone();
    let proc_name = spec.process.clone();
    let stable_id = if spec.id.is_empty() {
        app_name.clone()
    } else {
        spec.id.clone()
    };

    let file_path = match agent_registry::save_any(spec) {
        Ok(p) => p,
        Err(e) => return fail(&e),
    };
    let reloaded = crate::modules::agentbridge::notify_reload();
    let elapsed_ms = started.elapsed().as_millis() as u64;

    emit(&json!({
        "ok": true,
        "id": stable_id,
        "app": app_name,
        "process": proc_name,
        "detected": detected,
        "file_path": file_path,
        "reloaded": reloaded,
        "elapsed_ms": elapsed_ms,
    }));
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
                "name": "--connect <name>",
                "description": "极速一键接入（<1s）：匹配内置预设或运行中窗口，落盘 agents/<id>.json 并热通知设置页与灵动岛刷新"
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
