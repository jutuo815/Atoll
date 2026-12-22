// 快照：UI 唯一能看到的模块数据（ADR-002）。
//
// 规则：
//   · 模块永远在后台线程里跑，UI 只读这里的缓存，渲染路径上一次模块调用都没有；
//   · 失败不清空：保留上一次成功的数据 + 记录错误，UI 画「上次快照 + 数据源异常」；
//   · 从没成功过的模块没有 data，UI 画降级卡片。

use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::RwLock;

use super::clock::{self, LocalTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// 还没接（§11 后续步骤），不占线程
    Todo,
    /// 正常
    Ok,
    /// 本次刷新失败：data 是上一次的好数据，error 说明原因
    Error,
}

#[derive(Clone, Debug, Serialize)]
pub struct Snapshot {
    pub id: String,
    pub status: Status,
    pub data: Value,
    /// 最后一次成功的时间（epoch ms）；从没成功过是 0
    pub updated_at: i64,
    /// 本次刷新耗时，用于发现「慢模块」
    pub took_ms: u64,
    pub error: Option<String>,
    /// 单调递增，UI 用它判断要不要重画
    pub seq: u64,
}

impl Snapshot {
    pub fn todo(id: &'static str, hint: &str) -> Self {
        Self {
            id: id.to_string(),
            status: Status::Todo,
            data: json!({ "hint": hint }),
            updated_at: 0,
            took_ms: 0,
            error: None,
            seq: 0,
        }
    }

    /// `_now` 保留参数位只为调用方少改；时间戳统一取真实 UTC Unix 毫秒。
    pub fn ok(id: &'static str, data: Value, _now: &LocalTime, took_ms: u64) -> Self {
        Self {
            id: id.to_string(),
            status: Status::Ok,
            data,
            updated_at: clock::unix_ms(),
            took_ms,
            error: None,
            seq: 0,
        }
    }

    /// 失败：沿用上一次的 data / updated_at，只把状态改成 Error。
    pub fn fail(
        id: &'static str,
        prev: Option<Snapshot>,
        err: String,
        _now: &LocalTime,
        took_ms: u64,
    ) -> Self {
        let (data, updated_at) = match prev {
            Some(p) => (p.data, p.updated_at),
            None => (Value::Null, 0),
        };
        Self {
            id: id.to_string(),
            status: Status::Error,
            data,
            updated_at,
            took_ms,
            error: Some(err),
            seq: 0,
        }
    }

    #[allow(dead_code)] // 只有测试与「降级判断」用得到，前端自己看 data 是否为 null
    pub fn has_data(&self) -> bool {
        !self.data.is_null()
    }
}

/// 快照缓存。读多写少、不长期持锁、不跨 await。
#[derive(Default)]
pub struct Store {
    map: RwLock<HashMap<String, Snapshot>>,
}

impl Store {
    pub fn new() -> Self {
        Self::default()
    }

    /// 落库并返回**带正确 seq 的快照副本**：调用方拿返回值去 notify，
    /// 否则广播出去的 seq 恒为 0，前端无法判断新旧。
    pub fn put(&self, mut snap: Snapshot) -> Snapshot {
        let mut map = match self.map.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let id = snap.id.clone();
        let prev_seq = map.get(&id).map(|s| s.seq).unwrap_or(0);
        snap.seq = prev_seq + 1;
        // 只把真正的 Error 记为故障：Todo（还没接）和正常都不算坏（见 health.rs 约定）
        crate::engine::health::note(&id, snap.status != Status::Error);
        map.insert(id, snap.clone());
        snap
    }

    pub fn get(&self, id: &str) -> Option<Snapshot> {
        let map = match self.map.read() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        map.get(id).cloned()
    }

    pub fn all(&self) -> Vec<Snapshot> {
        let map = match self.map.read() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let mut v: Vec<Snapshot> = map.values().cloned().collect();
        v.sort_by(|a, b| a.id.cmp(&b.id));
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t() -> LocalTime {
        LocalTime {
            year: 2026,
            month: 12,
            day: 21,
            weekday: 1,
            hour: 9,
            minute: 30,
            second: 0,
            millis: 0,
        }
    }

    #[test]
    fn failure_keeps_last_good() {
        let store = Store::new();
        let good = Snapshot::ok("weather", json!({"temp_c": 8}), &t(), 3);
        store.put(good);
        let prev = store.get("weather");
        let bad = Snapshot::fail("weather", prev, "timeout".into(), &t(), 800);
        store.put(bad);

        let snap = store.get("weather").unwrap();
        assert_eq!(snap.status, Status::Error);
        assert_eq!(snap.error.as_deref(), Some("timeout"));
        assert_eq!(snap.data["temp_c"], 8, "失败必须保留上一次的好数据");
        assert!(snap.updated_at > 0);
        assert_eq!(snap.seq, 2);
    }

    #[test]
    fn failure_without_history_is_empty() {
        let store = Store::new();
        let bad = Snapshot::fail("quota", None, "no source".into(), &t(), 10);
        store.put(bad);
        let snap = store.get("quota").unwrap();
        assert!(!snap.has_data());
        assert_eq!(snap.updated_at, 0);
    }
}
