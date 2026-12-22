// 「岛自己现在健康吗」——很薄的一层：哪个模块取不到数据，作为独立的健康微状态呈现。
//
// 为什么不写在 agents.rs 里：模块拿不到别的模块的快照（框架故意不让模块互相看，
// 见 docs/MODULE.md）。所以由 `Store::put`（所有快照的唯一入口）顺手记一笔状态，
// agents 那边只读结论：哪几个模块现在取不到数据（不再伪装成一格「豆包 Agent」）。
//
// 只认 Error。Todo（还没接）和还没有快照（启动中）都不算坏——不然刚开机就会
// 报一堆"取不到数据"，那是噪音，不是事实。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

fn titles() -> &'static Mutex<HashMap<String, String>> {
    static M: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}

fn broken() -> &'static Mutex<Vec<(String, String)>> {
    static M: OnceLock<Mutex<Vec<(String, String)>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(Vec::new()))
}

/// 注册模块 id → 面板上那个中文名（翻成用户看得懂的一句话时用）
pub fn register(id: &str, title: &str) {
    if let Ok(mut m) = titles().lock() {
        m.insert(id.to_string(), title.to_string());
    }
}

/// 快照落库时顺手记一笔：这次是成功还是失败
pub fn note(id: &str, ok: bool) {
    let name = titles()
        .lock()
        .ok()
        .and_then(|m| m.get(id).cloned())
        .unwrap_or_else(|| id.to_string());

    if let Ok(mut list) = broken().lock() {
        list.retain(|(i, _)| i != id);
        if !ok {
            list.push((id.to_string(), name));
        }
    }
}

/// 现在取不到数据的模块（中文名）。空 = 都正常。
#[cfg(test)]
pub fn broken_modules() -> Vec<String> {
    broken()
        .lock()
        .map(|l| l.iter().map(|(_, t)| t.clone()).collect())
        .unwrap_or_default()
}

/// 带 id 版本：前端健康微状态点用它显示「哪个模块取不到数据」，点一下能翻到那一页。
pub fn broken_ids() -> Vec<(String, String)> {
    broken().lock().map(|l| l.clone()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_and_clears_failures() {
        register("weather_t", "天气");
        note("weather_t", false);
        assert!(broken_modules().contains(&"天气".to_string()));
        // 下一轮成功后要消失，不能永久挂在那儿
        note("weather_t", true);
        assert!(!broken_modules().contains(&"天气".to_string()));
    }

    #[test]
    fn unknown_module_falls_back_to_id() {
        note("mystery_t", false);
        assert!(broken_modules().contains(&"mystery_t".to_string()));
        note("mystery_t", true);
    }
}
