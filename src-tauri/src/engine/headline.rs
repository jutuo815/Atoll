// headline 仲裁（§3.3）。四条规则在这里实现，模块只负责「报候选」，不决定谁上长条。
//
//   1. 优先级：等你决定(1) > 出错(2) > 刚做完(3) > 正在跑(4) > 一般动态(5)
//   2. 去重：同一来源同一事件 60s 内不重复抢占（key = 模块 + 实体 + 事件类型）
//   3. 最短展示：上屏后至少 3s 不被同级或更低级抢占（防闪烁），更高优先级可以立刻插队
//   4. 过期：每条带 ttl（默认 5min），过期回落，长条回到时钟天气
//
// 时间用「毫秒数」入参而不是 Instant：规则是纯函数，测试能直接喂时间，
// 不用 sleep，也不会因为机器卡一下就跑出不稳定结果。

use std::collections::HashMap;
use std::time::Duration;

/// 一条要上长条的候选
#[derive(Clone, Debug)]
pub struct Candidate {
    /// 去重键：模块 + 实体 + 事件类型，例如 "agents:OpenCode:run"
    pub key: String,
    /// 1 最高。见上方优先级表
    pub prio: u8,
    /// 谁说的（Agent 名 / 模块名）
    pub app: String,
    /// 徽章上的字母（抽不到图标时退这个）
    pub letter: String,
    /// 长条上的一行字
    pub text: String,
    pub ttl: Duration,
}

/// 当前上屏的那条
#[derive(Clone, Debug)]
pub struct Shown {
    pub key: String,
    pub prio: u8,
    pub app: String,
    pub letter: String,
    pub text: String,
    pub since_ms: u64,
    pub ttl_ms: u64,
}

impl Shown {
    pub fn expired(&self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.since_ms) > self.ttl_ms
    }
    pub fn age_ms(&self, now_ms: u64) -> u64 {
        now_ms.saturating_sub(self.since_ms)
    }
}

pub struct Arbiter {
    shown: Option<Shown>,
    /// key → 上次上屏时间
    last: HashMap<String, u64>,
    min_show_ms: u64,
    dedupe_ms: u64,
}

impl Default for Arbiter {
    fn default() -> Self {
        Self::new()
    }
}

impl Arbiter {
    pub fn new() -> Self {
        Self {
            shown: None,
            last: HashMap::new(),
            min_show_ms: 3_000,
            dedupe_ms: 60_000,
        }
    }

    #[allow(dead_code)]
    pub fn current(&self) -> Option<&Shown> {
        self.shown.as_ref()
    }

    /// 从候选里挑一条。返回 (上屏的那条, 没上的条数)。
    ///
    /// `now_ms` 由调用方给（同一个时间基准即可，不需要是墙钟）。
    pub fn pick(&mut self, mut cands: Vec<Candidate>, now_ms: u64) -> (Option<Shown>, usize) {
        // 过期先清
        if let Some(s) = &self.shown {
            if s.expired(now_ms) {
                self.shown = None;
            }
        }

        // 去重：刚上过屏的 key 先摘掉，避免同一条反复抢。
        // **例外：当前正在显示的那条不参与去重** —— 否则它一被摘掉，
        // 排第二的（哪怕优先级更低）就会顶上来，长条反而变差了。
        let cur_key = self.shown.as_ref().map(|s| s.key.clone());
        cands.retain(|c| {
            if Some(&c.key) == cur_key.as_ref() {
                return true;
            }
            !matches!(self.last.get(&c.key), Some(t) if now_ms.saturating_sub(*t) < self.dedupe_ms)
        });

        // 稳定排序：优先级高的在前；同级保持模块给的顺序
        cands.sort_by_key(|c| c.prio);

        let challenger = cands.first().cloned();
        let others = cands.len().saturating_sub(1);

        let keep = match (&self.shown, &challenger) {
            // 还是同一条：算「事件还在发生」，刷新文字与计时，但不算重新抢占
            (Some(cur), Some(ch)) if ch.key == cur.key => {
                let mut s = cur.clone();
                s.text = ch.text.clone();
                s.app = ch.app.clone();
                s.prio = ch.prio;
                s.ttl_ms = ch.ttl.as_millis() as u64;
                s.since_ms = now_ms;
                self.shown = Some(s.clone());
                return (Some(s), others);
            }
            (Some(cur), Some(ch)) => {
                // 最短展示期内，只有严格更高的优先级能插队
                cur.age_ms(now_ms) < self.min_show_ms && ch.prio >= cur.prio
            }
            (Some(_), None) => true,
            _ => false,
        };

        if keep {
            return (self.shown.clone(), others);
        }

        match challenger {
            Some(c) => {
                let shown = Shown {
                    key: c.key.clone(),
                    prio: c.prio,
                    app: c.app,
                    letter: c.letter,
                    text: c.text,
                    since_ms: now_ms,
                    ttl_ms: c.ttl.as_millis() as u64,
                };
                self.last.insert(c.key, now_ms);
                self.shown = Some(shown.clone());
                (Some(shown), others)
            }
            None => (self.shown.clone(), 0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(key: &str, prio: u8, text: &str) -> Candidate {
        Candidate {
            key: key.into(),
            prio,
            app: "X".into(),
            letter: "X".into(),
            text: text.into(),
            ttl: Duration::from_secs(300),
        }
    }

    #[test]
    fn higher_priority_wins() {
        let mut a = Arbiter::new();
        let (s, others) = a.pick(
            vec![cand("run", 4, "正在跑"), cand("wait", 1, "等你点头")],
            0,
        );
        assert_eq!(s.unwrap().text, "等你点头");
        assert_eq!(others, 1);
    }

    #[test]
    fn min_show_blocks_same_level_but_not_higher() {
        let mut a = Arbiter::new();
        a.pick(vec![cand("a", 3, "A 做完了")], 0);
        // 1s 后同级来抢：留着 A
        let (s, _) = a.pick(vec![cand("b", 3, "B 做完了")], 1_000);
        assert_eq!(s.unwrap().text, "A 做完了");
        // 1s 后更高优先级来：立刻换
        let (s, _) = a.pick(vec![cand("b", 1, "B 等你点头")], 1_000);
        assert_eq!(s.unwrap().text, "B 等你点头");
    }

    #[test]
    fn dedupe_blocks_repeat_preemption_for_a_minute() {
        // 一条被换下去之后，60s 内不许再抢回来（哪怕它优先级更高），
        // 免得两条消息来回跳。
        let mut a = Arbiter::new();
        a.pick(vec![cand("a", 1, "A 等你点头")], 0); // 先上 A
        let (s, _) = a.pick(vec![cand("b", 2, "B 出错了")], 10_000); // 10s 后 B 顶掉 A
        assert_eq!(s.unwrap().text, "B 出错了");
        let (s, _) = a.pick(vec![cand("a", 1, "A 等你点头")], 20_000); // A 想抢回来：被去重拦住
        assert_eq!(s.unwrap().text, "B 出错了");
        let (s, _) = a.pick(vec![cand("a", 1, "A 等你点头")], 75_000); // 过了一分钟才允许
        assert_eq!(s.unwrap().text, "A 等你点头");
    }

    #[test]
    fn current_item_is_not_evicted_by_its_own_dedupe() {
        // 回归：15s 后同一批候选再报一次，不能因为去重把第一优先摘掉、
        // 让第二优先（这里 Gemini 的空闲）顶上来。
        let mut a = Arbiter::new();
        let cands = || {
            vec![
                cand("wait", 1, "Antigravity 等你点头"),
                cand("idle", 3, "Gemini · 空闲"),
            ]
        };
        a.pick(cands(), 0);
        let (s, _) = a.pick(cands(), 15_000);
        assert_eq!(s.unwrap().text, "Antigravity 等你点头");
        // 60s 后同一条还在显示，也不该跳
        let (s, _) = a.pick(cands(), 75_000);
        assert_eq!(s.unwrap().text, "Antigravity 等你点头");
    }

    #[test]
    fn ttl_expiry_falls_back_to_empty() {
        let mut a = Arbiter::new();
        let mut c = cand("k", 1, "等你点头");
        c.ttl = Duration::from_secs(5);
        a.pick(vec![c], 0);
        let (s, _) = a.pick(vec![], 6_000);
        assert!(s.is_none(), "过期后应回落到空（长条显示时钟天气）");
    }
}
