// 还没接的模块：一个类型覆盖全部，省得为占位写四份样板。
// 特征是 status = Todo、cost = NONE：框架不会为它起线程，禁用/启用都是零开销。
// 以后接新模块时用 `todo::new(...)` 当占位（目前所有模块都接上了，留作模板）。
#![allow(dead_code)]

use serde_json::{json, Value};
use std::time::Duration;

use crate::engine::module::{Cost, Module};
use crate::engine::snapshot::Status;

pub struct Todo {
    id: &'static str,
    title: &'static str,
    hint: &'static str,
    step: &'static str,
}

impl Module for Todo {
    fn id(&self) -> &'static str {
        self.id
    }
    fn title(&self) -> &'static str {
        self.title
    }
    fn interval(&self) -> Duration {
        Duration::ZERO
    }
    fn cost(&self) -> Cost {
        Cost::NONE
    }
    fn status(&self) -> Status {
        Status::Todo
    }
    fn fetch(&self) -> Result<Value, String> {
        Ok(json!({ "hint": self.hint, "step": self.step }))
    }
}

pub fn new(
    id: &'static str,
    title: &'static str,
    hint: &'static str,
    step: &'static str,
) -> Box<dyn Module> {
    Box::new(Todo {
        id,
        title,
        hint,
        step,
    })
}
