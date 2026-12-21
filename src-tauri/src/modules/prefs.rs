// 偏好设置：把当前配置当成一个模块的「数据」暴露出去。
//
// 这样设置面板不需要另起一套数据通道：它就是个普通模块，
// 改动走 save_config 命令，改完 refresh 一下就能看到新值。

use serde_json::Value;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::engine::module::{Cost, Module};

pub struct Prefs {
    cfg: Arc<Mutex<crate::engine::config::Config>>,
}

impl Module for Prefs {
    fn id(&self) -> &'static str {
        "prefs"
    }
    fn title(&self) -> &'static str {
        "设置"
    }
    fn interval(&self) -> Duration {
        Duration::from_secs(2)
    }
    fn cost(&self) -> Cost {
        Cost::THREAD
    }

    fn fetch(&self) -> Result<Value, String> {
        let cfg = self.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
        let mut v = serde_json::to_value(&*cfg).map_err(|e| e.to_string())?;
        if let Some(obj) = v.as_object_mut() {
            // 把所有模块 id 一起给前端，设置面板才知道有哪些可选项
            obj.insert(
                "path".into(),
                serde_json::json!(crate::engine::config::path().display().to_string()),
            );
        }
        Ok(v)
    }
}

pub fn module(cfg: Arc<Mutex<crate::engine::config::Config>>) -> Box<dyn Module> {
    Box::new(Prefs { cfg })
}
