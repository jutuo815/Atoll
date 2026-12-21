// 模块总装：加一个模块只改这里一行。
//
// 顺序就是面板翻页顺序（前端 descriptor 里还有自己的 order，两边以 id 对齐，
// 顺序以这里为准更省心：前端按后端 catalog 的顺序排）。

pub mod agents;
pub mod calendar;
pub mod clip;
pub mod clipboard;
pub mod demo;
pub mod prefs;
pub mod quota;
pub mod search;
pub mod todo;
pub mod weather;

use std::sync::{Arc, Mutex};

use crate::engine::config::Config;
use crate::engine::module::Module;

pub type CfgHandle = Arc<Mutex<Config>>;

pub fn build(cfg: CfgHandle) -> Vec<Arc<dyn Module>> {
    vec![
        Arc::from(calendar::module()),
        Arc::from(agents::module(cfg.clone())),
        Arc::from(quota::module()),
        Arc::from(weather::module(cfg.clone())),
        Arc::from(search::module()),
        Arc::from(clipboard::module()),
        Arc::from(clip::module(cfg.clone())),
        Arc::from(prefs::module(cfg)),
        Arc::from(demo::module()),
    ]
}
