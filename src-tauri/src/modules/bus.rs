// 模块间反转共享总线：agents 侧发布「在岛 Agent」列表，quota 等消费方只读总线，
// 避免 quota 反向直接引用 agents 模块。
//
// 写入方：agents 模块每次刷新在岛集合时调用 publish_active / clear_active。
// 读取方：quota 模块（额度行、设置页候选）调用 read_active，不感知写入方内部结构。

use std::sync::{OnceLock, RwLock};

fn bus() -> &'static RwLock<Vec<String>> {
    static B: OnceLock<RwLock<Vec<String>>> = OnceLock::new();
    B.get_or_init(|| RwLock::new(Vec::new()))
}

/// 发布最新在岛 Agent 列表（agents 刷新时调用）。
pub fn publish_active(apps: &[String]) {
    if let Ok(mut g) = bus().write() {
        *g = apps.to_vec();
    }
}

/// 读取在岛 Agent 列表（quota 等只读消费方调用）。
pub fn read_active() -> Vec<String> {
    bus().read().map(|g| g.clone()).unwrap_or_default()
}

/// 清空在岛 Agent 列表（模块停用 / 退出时调用）。
pub fn clear_active() {
    if let Ok(mut g) = bus().write() {
        g.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bus_publish_read_clear_round_trip() {
        publish_active(&["OpenCode".into(), "Claude Code".into()]);
        let mut got = read_active();
        got.sort();
        assert_eq!(got, vec!["Claude Code", "OpenCode"]);
        clear_active();
        assert!(read_active().is_empty());
    }
}
