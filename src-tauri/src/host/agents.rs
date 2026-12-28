//! Agent 状态 / 跳转 / 审批 / 钩子 / 适配器 / 发现命令域。

use serde_json::{json, Value};
use tauri::{Emitter, State};

use crate::host::{
    log_emit_err, log_line, AtollState, MODULE_AGENTS, MODULE_QUOTA,
};
use crate::modules::agent_adapters::{
    self, AgentAdapterSpec, IconRule, InspectReport, ProbeDiagnostics, UiaDiff,
};
use crate::modules::agent_registry;
// UiaSnapshot 定义在 agent_uia 模块（契约 §2.1 的侦察结构族），这里直接引用避免再绕一层重导出。
use crate::modules::agent_uia::UiaSnapshot;

fn agent_process_keys(app: &str) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    if let Some(s) = crate::engine::icon::known()
        .into_iter()
        .find(|s| s.app.eq_ignore_ascii_case(app))
    {
        keys.extend(s.process_keys());
    }
    if keys.is_empty() {
        if let Some(av) = crate::modules::agent_adapters::load_all()
            .into_iter()
            .find(|a| a.spec.app.eq_ignore_ascii_case(app))
        {
            keys.extend(av.spec.process_keys());
        }
    }
    if keys.is_empty() {
        keys.push(app.trim().to_ascii_lowercase());
    }
    keys
}

fn focus_agent_app(app: &str) -> Result<String, String> {
    let mut last = String::new();
    for key in agent_process_keys(app) {
        match crate::engine::activate::focus_app(&key) {
            Ok(msg) => return Ok(msg),
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn peek_agent_app(app: &str) -> Result<String, String> {
    let mut last = String::new();
    for key in agent_process_keys(app) {
        match crate::engine::activate::peek_app(&key) {
            Ok(msg) => return Ok(msg),
            Err(e) => last = e,
        }
    }
    Err(last)
}

#[tauri::command]
pub fn focus_app(app: String) -> Result<String, String> {
    focus_agent_app(&app)
}

#[tauri::command]
pub fn focus_agent_session(
    app: String,
    pid: Option<u32>,
    project: Option<String>,
) -> Result<String, String> {
    let mut last = String::new();
    for key in agent_process_keys(&app) {
        match crate::engine::activate::focus_agent(&key, pid, project.as_deref()) {
            Ok(msg) => return Ok(msg),
            Err(e) => last = e,
        }
    }
    Err(last)
}

#[tauri::command]
pub fn resolve_agent_approval(
    state: State<'_, AtollState>,
    approval_id: String,
    decision: String,
    reason: Option<String>,
    app: Option<String>,
    pid: Option<u32>,
    project: Option<String>,
) -> Result<String, String> {
    let dec = match decision.trim().to_ascii_lowercase().as_str() {
        "allow" | "approve" => crate::modules::agent_store::ApprovalDecision::Allow,
        "deny" | "reject" => crate::modules::agent_store::ApprovalDecision::Deny(reason),
        _ => crate::modules::agent_store::ApprovalDecision::Fallback,
    };
    let is_fallback = matches!(dec, crate::modules::agent_store::ApprovalDecision::Fallback);
    let msg = crate::modules::agent_store::resolve_approval(&approval_id, dec)?;
    state.registry.refresh(MODULE_AGENTS);
    if is_fallback {
        if let Some(a) = app.as_deref().filter(|s| !s.is_empty()) {
            if let Err(e) = focus_agent_session(a.to_string(), pid, project) {
                log_line(&format!("[agents] 兜底唤起窗口失败：{e}"));
            }
        }
    }
    Ok(msg)
}

#[tauri::command]
pub fn agent_hooks_status() -> crate::modules::agent_install::AgentHooksStatus {
    crate::modules::agent_install::hooks_status()
}

#[tauri::command]
pub fn agent_hook_install(id: String) -> Result<String, String> {
    crate::modules::agent_install::install_hook(&id)
}

#[tauri::command]
pub fn agent_hook_uninstall(id: String) -> Result<String, String> {
    crate::modules::agent_install::uninstall_hook(&id)
}

#[tauri::command]
pub fn agent_hook_test(state: State<'_, AtollState>, app: Option<String>) -> Result<String, String> {
    let msg = crate::modules::agent_install::send_test_signal(app.as_deref().unwrap_or("Claude Code"));
    state.registry.refresh(MODULE_AGENTS);
    Ok(msg)
}

#[tauri::command]
pub fn agent_adapters_list() -> Vec<crate::modules::agent_adapters::AdapterView> {
    crate::modules::agent_adapters::load_all()
}

#[tauri::command]
pub fn agent_adapter_save(
    app_handle: tauri::AppHandle,
    state: State<'_, AtollState>,
    spec: AgentAdapterSpec,
) -> Result<String, String> {
    let app_name = spec.app.clone();
    // 落盘统一走注册表（agents/<id>.json），适配器目录只是旧版兼容读取路径
    let msg = agent_registry::save(spec)?;
    {
        let mut c = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
        if !c.agents.added.iter().any(|a| a.eq_ignore_ascii_case(&app_name)) {
            c.agents.added.push(app_name.clone());
        }
        c.agents.hidden.retain(|h| !h.eq_ignore_ascii_case(&app_name));
        if let Err(e) = c.save() {
            log_line(&format!("[agents] 配置落盘失败：{e}"));
        }
    }
    log_emit_err("agents cfg-changed", app_handle.emit("atoll://cfg-changed", ()));
    state.registry.refresh(MODULE_AGENTS);
    state.registry.refresh(MODULE_QUOTA);
    Ok(msg)
}

#[tauri::command]
pub fn agent_adapter_delete(
    app_handle: tauri::AppHandle,
    state: State<'_, AtollState>,
    app: String,
) -> Result<String, String> {
    // 真删注册表文件（能加就能删）+ 清掉该 App 全部活跃会话；
    // id 传空串表示不涉及原生 Hook（Hook 型 Agent 的卸载统一走 agent_remove）。
    let msg = crate::modules::agent_install::remove_agent("", &app)?;
    {
        // 旧版兼容配置同步清干净，否则 config.agents.added 会让已删 Agent 刷新后残留
        let mut c = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
        c.agents.added.retain(|a| !a.eq_ignore_ascii_case(&app));
        c.agents.hidden.retain(|h| !h.eq_ignore_ascii_case(&app));
        if let Err(e) = c.save() {
            log_line(&format!("[agents] 配置落盘失败：{e}"));
        }
    }
    log_emit_err("agents cfg-changed", app_handle.emit("atoll://cfg-changed", ()));
    state.registry.refresh(MODULE_AGENTS);
    state.registry.refresh(MODULE_QUOTA);
    Ok(msg)
}

#[tauri::command]
pub fn agent_adapter_test(spec: crate::modules::agent_adapters::AgentAdapterSpec) -> String {
    crate::modules::agent_adapters::test_adapter(&spec)
}

#[tauri::command]
pub fn agent_running_apps() -> Vec<crate::modules::agent_adapters::RunningAppOption> {
    crate::modules::agent_adapters::list_running_apps()
}

#[tauri::command]
pub fn agent_integration_prompt() -> String {
    crate::modules::agent_adapters::integration_prompt()
}

#[tauri::command]
pub fn agent_manage_state(state: State<'_, AtollState>) -> crate::modules::agent_install::AgentManageState {
    let (added, hidden) = state
        .cfg
        .lock()
        .map(|c| (c.agents.added.clone(), c.agents.hidden.clone()))
        .unwrap_or_default();
    crate::modules::agent_install::manage_state(&added, &hidden)
}

#[tauri::command]
pub fn agent_add_discovered(
    app_handle: tauri::AppHandle,
    state: State<'_, AtollState>,
    id: String,
) -> Result<String, String> {
    let (app_name, msg) = crate::modules::agent_install::add_discovered(&id)?;
    {
        let mut c = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
        if !c.agents.added.iter().any(|a| a.eq_ignore_ascii_case(&app_name)) {
            c.agents.added.push(app_name.clone());
        }
        c.agents.hidden.retain(|h| !h.eq_ignore_ascii_case(&app_name));
        if let Err(e) = c.save() {
            log_line(&format!("[agents] 配置落盘失败：{e}"));
        }
    }
    log_emit_err("agents cfg-changed", app_handle.emit("atoll://cfg-changed", ()));
    state.registry.refresh(MODULE_AGENTS);
    state.registry.refresh(MODULE_QUOTA);
    Ok(msg)
}

#[tauri::command]
pub fn agent_remove(
    app_handle: tauri::AppHandle,
    state: State<'_, AtollState>,
    id: String,
    app: String,
) -> Result<String, String> {
    // 统一收口：卸原生 Hook（仅 Coding Agent 有 Hook 配置）+ 真删注册表 agents/<id>.json
    // + 清掉该 App 的**全部**活跃会话（不只 default / atoll-test，避免残留旧会话回岛）。
    let msg = crate::modules::agent_install::remove_agent(&id, &app)?;
    {
        let mut c = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
        c.agents.added.retain(|a| !a.eq_ignore_ascii_case(&app));
        // 注意：**不能**把 app 塞进 hidden —— 用户重新「+ 添加」后会被隐藏规则挡住，
        // 出现「加了却看不见」的假 bug。删除的真相是注册表文件不存在，不是隐藏。
        c.agents.hidden.retain(|h| !h.eq_ignore_ascii_case(&app));
        if let Err(e) = c.save() {
            log_line(&format!("[agents] 配置落盘失败：{e}"));
        }
    }
    log_emit_err("agents cfg-changed", app_handle.emit("atoll://cfg-changed", ()));
    state.registry.refresh(MODULE_AGENTS);
    state.registry.refresh(MODULE_QUOTA);
    Ok(msg)
}

#[tauri::command]
pub fn peek_app(app: String) -> Result<String, String> {
    peek_agent_app(&app)
}

#[tauri::command]
pub fn ack_agent(
    state: State<'_, AtollState>,
    app: String,
    need_id: String,
) -> Result<String, String> {
    if !crate::modules::agents::ack(&app, &need_id) {
        return Err("这条没有可处理的事（need_id 为空）".into());
    }
    state.registry.refresh(MODULE_AGENTS);
    match focus_agent_app(&app) {
        Ok(msg) => Ok(format!("已处理 · {msg}")),
        Err(e) => Ok(format!("已处理 · 窗口没提起来：{e}")),
    }
}

// ── v3 注册表 / 诊断 / 图标 / UIA 差分命令（契约 §2.5）───────────────────────

/// 按注册表 id / 显示名解析 Agent 规格；未命中返回错误。
fn resolve_spec(app: &str) -> Result<AgentAdapterSpec, String> {
    if let Some(entry) = agent_registry::get(app) {
        return Ok(entry.spec);
    }
    agent_adapters::load_all()
        .into_iter()
        .find(|a| a.spec.app.eq_ignore_ascii_case(app))
        .map(|a| a.spec)
        .ok_or_else(|| format!("未找到 Agent：{app}"))
}

/// 用规格拼图标引擎请求（契约 §2.4 `IconRequest`）。
/// 与 `modules/agents/mod.rs` 保持一致：桌面型只认主进程名抽图，避免 helper 子进程图标覆盖主图标。
fn icon_request(spec: &AgentAdapterSpec, pid: Option<u32>) -> crate::engine::icon::IconRequest {
    let keys = spec.process_keys();
    let process_keys = if spec.desktop {
        let m = spec
            .process
            .trim()
            .trim_end_matches(".exe")
            .to_ascii_lowercase();
        if m.is_empty() {
            keys
        } else {
            vec![m]
        }
    } else {
        keys
    };
    crate::engine::icon::IconRequest {
        app: spec.app.clone(),
        process_keys,
        desktop: spec.desktop,
        exe: spec.icon.as_ref().and_then(|i| i.exe.clone()),
        package_family: spec.package_family.clone(),
        icon_path: spec.icon.as_ref().and_then(|i| i.path.clone()),
        icon_data_url: spec.icon.as_ref().and_then(|i| i.data_url.clone()),
        pid,
    }
}

/// 图标命中信息（doctor / 诊断命令复用）：先走内存缓存，未命中再同步真抽。
fn icon_info(spec: &AgentAdapterSpec) -> Value {
    let req = icon_request(spec, None);
    match crate::engine::icon::resolve_cached(&req).or_else(|| crate::engine::icon::resolve(&req)) {
        Some(r) => json!({ "hit": true, "source": r.source, "rev": r.rev }),
        None => json!({ "hit": false, "source": Value::Null, "rev": Value::Null }),
    }
}

/// 注册表全量列表（agents/*.json，热加载；内置模板不落盘）。
///
/// 在 `RegistryEntry` 之上顺带下发**已解析的图标**与来源、以及本机存在状态 `present` / `online`：
/// 设置页徽章预览与长条使用同一份抽图逻辑与缓存，并可明确标注“本机未检测到”的条目。
#[tauri::command]
pub fn agent_registry_list() -> Vec<Value> {
    let hooks = crate::modules::agent_install::hooks_status();
    let running: std::collections::HashSet<String> = agent_adapters::list_running_apps()
        .into_iter()
        .map(|r| r.process.trim().trim_end_matches(".exe").to_ascii_lowercase())
        .collect();
    agent_registry::list()
        .into_iter()
        .map(|e| {
            let req = icon_request(&e.spec, None);
            let hit = crate::engine::icon::resolve_cached(&req)
                .or_else(|| crate::engine::icon::resolve(&req));
            let keys = e.spec.process_keys();
            let online = keys.iter().any(|k| running.contains(k));
            let hook_installed = hooks.items.iter().any(|h| {
                h.installed
                    && (h.id.eq_ignore_ascii_case(&e.spec.id)
                        || h.app.eq_ignore_ascii_case(&e.spec.app))
            });
            let exe_exists = e
                .spec
                .icon
                .as_ref()
                .and_then(|i| i.exe.as_deref())
                .map(|p| std::path::Path::new(&agent_adapters::expand_env_path(p)).is_file())
                .unwrap_or(false);
            let icon_present = hit
                .as_ref()
                .map(|r| r.source != "custom")
                .unwrap_or(false);
            let present = online || hook_installed || exe_exists || icon_present;
            json!({
                "spec": e.spec,
                "file_path": e.file_path,
                "builtin": e.builtin,
                "icon": hit.as_ref().map(|r| r.data_url.clone()),
                "icon_source": hit.as_ref().map(|r| r.source),
                "icon_rev": hit.as_ref().map(|r| r.rev.clone()),
                "brand_color": crate::engine::icon::brand_color_for(
                    &e.spec.app,
                    e.spec.brand_color.as_deref(),
                ),
                "present": present,
                "online": online,
            })
        })
        .collect()
}

/// 某 Agent 的各探针层诊断详情（进程 / UIA / IO 流 / Watch / 标题 + 最终裁决）。
#[tauri::command]
pub fn agent_diagnostics(app: String) -> ProbeDiagnostics {
    // 规格缺失时退到默认规格：探针层会在进程层报“未命中”，不向上抛错（契约签名固定）
    let spec = resolve_spec(&app).unwrap_or_default();
    agent_adapters::diagnostics(&spec)
}

/// 强制刷新某 Agent 图标：清缓存后重新抽图，返回命中来源。
#[tauri::command]
pub fn agent_icon_refresh(
    app_handle: tauri::AppHandle,
    state: State<'_, AtollState>,
    app: String,
) -> Result<String, String> {
    let entry = agent_registry::get(&app).ok_or_else(|| format!("未找到 Agent：{app}"))?;
    // 清内存 + 磁盘缓存，强制按当前规格重新抽图（契约 §2.4 `invalidate`）
    crate::engine::icon::invalidate(&entry.spec.app);
    let req = icon_request(&entry.spec, None);
    let res = crate::engine::icon::resolve(&req)
        .ok_or_else(|| "重新抽图未命中，已退回字母兜底".to_string())?;
    state.registry.refresh(MODULE_AGENTS);
    log_emit_err("agents cfg-changed", app_handle.emit("atoll://cfg-changed", ()));
    Ok(res.source.to_string())
}

/// 给某 Agent 设置自定义图标（本地路径或 data URL），写回注册表规格并刷新图标缓存。
#[tauri::command]
pub fn agent_icon_set(
    app_handle: tauri::AppHandle,
    state: State<'_, AtollState>,
    app: String,
    path: Option<String>,
    data_url: Option<String>,
) -> Result<String, String> {
    let mut entry = agent_registry::get(&app).ok_or_else(|| format!("未找到 Agent：{app}"))?;
    let mut rule = entry.spec.icon.unwrap_or(IconRule {
        path: None,
        data_url: None,
        exe: None,
    });
    if let Some(p) = path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        rule.path = Some(p.to_string());
    }
    if let Some(d) = data_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        rule.data_url = Some(d.to_string());
    }
    entry.spec.icon = Some(rule);
    agent_registry::save(entry.spec)?;
    crate::engine::icon::invalidate(&app);
    state.registry.refresh(MODULE_AGENTS);
    log_emit_err("agents cfg-changed", app_handle.emit("atoll://cfg-changed", ()));
    Ok("图标已更新".into())
}

/// 侦察指定进程：进程树 / 可见窗口（含 UWP 宿主标记）/ UIA 控件 / 实时 I/O / 图标抽取。
#[tauri::command]
pub fn agent_inspect(process: String) -> InspectReport {
    agent_adapters::inspect_process(&process)
}

/// 岛内自检：bridge 连通性 + 全部已加载 Agent 的图标命中与探针层诊断（CLI --doctor 的 GUI 对等实现）。
#[tauri::command]
pub fn agent_doctor() -> Value {
    let agents = agent_registry::list()
        .into_iter()
        .map(|entry| {
            let spec = entry.spec;
            let diagnostics = agent_adapters::diagnostics(&spec);
            json!({
                "id": entry.file_path,
                "app": spec.app,
                "process": spec.process,
                "icon": icon_info(&spec),
                "diagnostics": diagnostics,
            })
        })
        .collect::<Vec<_>>();
    json!({
        "ok": true,
        "bridge": {
            "port": crate::modules::agentbridge::current_port(),
            "listening": crate::modules::agentbridge::is_listening(),
            "auth_ready": crate::modules::agentbridge::current_token().is_some(),
        },
        "agents": agents,
    })
}

/// UIA 差分嗅探：抓一份当前控件快照，供前端与“空闲快照”做 diff。
#[tauri::command]
pub fn agent_uia_sample(app: String) -> Option<UiaSnapshot> {
    let spec = resolve_spec(&app).ok()?;
    agent_adapters::uia_snapshot(&spec)
}

/// UIA 差分嗅探：对比空闲 / 忙碌两份快照，产出建议规则（busy/wait 按钮与控件命中）。
#[tauri::command]
pub fn agent_uia_diff(_app: String, idle: UiaSnapshot, busy: UiaSnapshot) -> UiaDiff {
    agent_adapters::uia_diff(&idle, &busy)
}

// ── Web Bridge 宿主注册（扩展装好 / 扩展 ID 变了之后要重新注册）──────────────

/// 重新写 Native Messaging 宿主清单 + Chrome/Edge 注册表项。
#[tauri::command]
pub fn agent_webbridge_register() -> Result<String, String> {
    crate::modules::agent_webbridge::register_host()
}

/// 卸载 Native Messaging 宿主注册表项（清单文件保留，避免浏览器句柄占用报错）。
#[tauri::command]
pub fn agent_webbridge_unregister() -> Result<String, String> {
    crate::modules::agent_webbridge::unregister_host()?;
    Ok("已卸载 Web Bridge 宿主注册".into())
}

/// 微软在线神经语音合成：在后台阻塞线程池执行网络请求，返回 `data:audio/mpeg;base64,...`。
#[tauri::command]
pub async fn tts_speak(
    state: State<'_, AtollState>,
    text: String,
    voice: Option<String>,
    rate: Option<i32>,
) -> Result<String, String> {
    let (def_voice, def_rate, proxy) = state
        .cfg
        .lock()
        .map(|c| {
            (
                c.agents.tts_voice.clone(),
                c.agents.tts_rate,
                c.proxy_url.clone(),
            )
        })
        .unwrap_or_else(|_| ("zh-CN-XiaoxiaoNeural".into(), 0, String::new()));
    let v = voice.unwrap_or(def_voice);
    let r = rate.unwrap_or(def_rate);
    tauri::async_runtime::spawn_blocking(move || {
        crate::engine::tts::synthesize_data_url(
            &text,
            Some(&v),
            Some(r),
            if proxy.trim().is_empty() {
                None
            } else {
                Some(proxy.as_str())
            },
        )
    })
    .await
    .map_err(|e| format!("语音线程异常：{e}"))?
}
