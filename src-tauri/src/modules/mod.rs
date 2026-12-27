// 模块总装：加一个模块只改这里一行。
//
// 顺序就是面板翻页顺序（前端 descriptor 里还有自己的 order，两边以 id 对齐，
// 顺序以这里为准更省心：前端按后端 catalog 的顺序排）。
//
// prefs（设置）已从后台轮询模块下线：设置页只存在于托盘打开的独立窗口
// （ui/prefs.html + prefs.js），岛的长条/面板里不再有这一页，也不再为它每 3s 读一次 config.json。

pub mod agent_adapters;
pub mod agent_cli;
pub mod agent_install;
pub mod agent_io;
pub mod agent_probes;
pub mod agent_registry;
pub mod agent_store;
pub mod agent_uia;
pub mod agent_webbridge;
pub mod agentbridge;
pub mod agents;
pub mod assistant;
pub mod bus;
pub mod calendar;
pub mod clip;
pub mod onboarding;
pub mod clipboard;
pub mod demo;
pub mod quota;
pub mod search;
pub mod stash;
pub mod todo;
pub mod weather;

use std::sync::{Arc, Mutex};

use crate::engine::config::Config;
use crate::engine::module::Module;

pub type CfgHandle = Arc<Mutex<Config>>;

pub fn build(cfg: CfgHandle) -> Vec<Arc<dyn Module>> {
    let mut list: Vec<Arc<dyn Module>> = vec![
        Arc::from(calendar::module(cfg.clone())),
        Arc::from(assistant::module(cfg.clone())),
        Arc::from(agents::module(cfg.clone())),
        Arc::from(quota::module(cfg.clone())),
        Arc::from(weather::module(cfg.clone())),
        Arc::from(search::module(cfg.clone())),
        Arc::from(clipboard::module(cfg.clone())),
        Arc::from(clip::module(cfg.clone())),
    ];
    // 示例模块（demo）只在 debug 构建或显式 ATOLL_ENABLE_DEMO=1 时注册，正式安装包默认不带
    let demo_enabled = cfg!(debug_assertions)
        || std::env::var("ATOLL_ENABLE_DEMO").map(|v| v == "1").unwrap_or(false);
    if demo_enabled {
        list.push(Arc::from(demo::module()));
    }
    list
}