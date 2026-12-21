// 示例模块：新增模块的活模板（复制这个文件改名就是新模块）。
// 默认关闭（enabled_by_default = false），所以平时零开销；
// 打开后它会每 5 秒报一次计数，用来验证「插一个模块就能显示」这条判据。

use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::engine::clock;
use crate::engine::module::{Cost, Module};

struct Demo {
    hits: AtomicU64,
}

impl Module for Demo {
    fn id(&self) -> &'static str {
        "demo"
    }
    fn title(&self) -> &'static str {
        "示例模块"
    }
    fn interval(&self) -> Duration {
        Duration::from_secs(5)
    }
    fn cost(&self) -> Cost {
        Cost::THREAD
    }
    fn enabled_by_default(&self) -> bool {
        false
    }

    fn fetch(&self) -> Result<Value, String> {
        let n = self.hits.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(json!({
            "hits": n,
            "at": clock::now().epoch_ms(),
            "note": "这就是一个新模块：Rust 两个函数 + 前端一份 descriptor",
        }))
    }
}

pub fn module() -> Box<dyn Module> {
    Box::new(Demo {
        hits: AtomicU64::new(0),
    })
}
