//! Agent 状态 / 跳转 / 审批 / 钩子 / 适配器 / 发现命令域。

use tauri::{Emitter, State};

use crate::host::{
    log_emit_err, log_line, AtollState, MODULE_AGENTS, MODULE_QUOTA,
};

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
    spec: crate::modules::agent_adapters::AgentAdapterSpec,
) -> Result<String, String> {
    let app_name = spec.app.clone();
    let msg = crate::modules::agent_adapters::save_adapter(spec)?;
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
pub fn agent_adapter_delete(state: State<'_, AtollState>, app: String) -> Result<String, String> {
    let msg = crate::modules::agent_adapters::delete_adapter(&app)?;
    state.registry.refresh(MODULE_AGENTS);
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
    let msg = crate::modules::agent_install::remove_agent(&id, &app)?;
    {
        let mut c = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
        c.agents.added.retain(|a| !a.eq_ignore_ascii_case(&app));
        if !c.agents.hidden.iter().any(|h| h.eq_ignore_ascii_case(&app)) {
            c.agents.hidden.push(app);
        }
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
