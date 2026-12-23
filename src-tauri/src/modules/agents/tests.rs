use super::*;
use super::signal::{Signal, parse_needs, parse_signal};
use crate::modules::agent_probes::WriteWatch;
use serde_json::json;

#[test]
fn filter_keeps_running_or_attention_signal_only() {
    assert!(should_show(true, None), "进程在跑要上岛");
    assert!(!should_show(false, None), "没进程没信号不上岛");
    let mut sig = Signal {
        app: "Muse".into(),
        state: "wait".into(),
        text: "等你确认".into(),
        need_id: "sig:1".into(),
        elapsed_ms: None,
        age_secs: 1,
    };
    assert!(should_show(false, Some(&sig)), "wait 信号上岛");
    sig.state = "run".into();
    assert!(!should_show(false, Some(&sig)), "run 信号不能把离线进程留在岛上");
    sig.state = "err".into();
    assert!(should_show(false, Some(&sig)), "err 信号上岛");
    sig.state = "idle".into();
    assert!(!should_show(false, Some(&sig)), "idle 不算活跃信号");
    sig.state = "done".into();
    assert!(!should_show(false, Some(&sig)), "done 绝不强留已退出的程序");
    assert!(should_show(true, Some(&sig)), "进程在跑仍要上岛");
    sig.state = "wait".into();
    sig.age_secs = SIGNAL_RETAIN_SECS;
    assert!(should_show(false, Some(&sig)));
    sig.age_secs = SIGNAL_RETAIN_SECS + 1;
    assert!(!should_show(false, Some(&sig)), "超过短 TTL 的旧 wait 不许强留");
}

#[test]
fn antigravity_write_watch_runs_only_while_writes_are_fresh() {
    let m = |x: i64| x as u64;
    let mut old = WriteWatch::default();
    let t = 1_800_000_000_000i64;
    assert!(!old.observe((1000, m(t - 180_000)), t - 180_000, t));
    let mut w = WriteWatch::default();
    assert!(w.observe((1000, m(t)), t, t));
    assert!(w.observe((1000, m(t)), t, t + 7_999));
    assert!(!w.observe((1000, m(t)), t, t + 8_001));
    assert!(w.observe((1400, m(t + 9_000)), t + 9_000, t + 9_000));
}

#[test]
fn high_cpu_without_signal_or_write_is_idle() {
    assert!(!is_busy(true, false, false));
    assert!(is_busy(true, false, true));
    assert!(is_busy(true, true, false));
    assert!(!is_busy(false, true, true));
}

#[test]
fn desktop_up_requires_main_process_or_visible_window() {
    assert!(desktop_is_up(true, None));
    assert!(desktop_is_up(false, Some("opencode")));
    assert!(!desktop_is_up(false, None));
}

#[test]
fn priority_table_matches_doc() {
    assert_eq!(prio_of("wait"), Some(1));
    assert_eq!(prio_of("err"), Some(2));
    assert_eq!(prio_of(""), Some(3));
    assert_eq!(prio_of("run"), Some(4));
    assert_eq!(prio_of("thinking"), None);
}

#[test]
fn headline_text_is_short_and_factual() {
    assert_eq!(
        text_of("Antigravity", "wait", "等你点头"),
        "Antigravity 等你点头"
    );
    assert_eq!(
        text_of("OpenCode", "run", "正在跑 · 改登录页"),
        "OpenCode 正在跑"
    );
    assert_eq!(text_of("Muse", "", "做完了 · 星芽宣传片"), "Muse 做完了");
    assert_eq!(text_of("Gemini", "", "空闲"), "Gemini · 空闲");
}

#[test]
fn window_title_is_clipped_not_dropped() {
    assert_eq!(clip("短标题", 10), "短标题");
    let long = "一个特别特别长的窗口标题，长到一行放不下还得截断才行";
    let out = clip(long, 12);
    assert_eq!(out.chars().count(), 12);
    assert!(out.ends_with('…'));
}

#[test]
fn needs_parse_keeps_only_complete_pairs() {
    let got = parse_needs("OpenCode:等你选模型| Muse : 等你确认发布 |半截|:空应用|Muse:");
    assert_eq!(
        got,
        vec![
            ("OpenCode".to_string(), "等你选模型".to_string()),
            ("Muse".to_string(), "等你确认发布".to_string()),
        ]
    );
    assert!(parse_needs("").is_empty());
}

#[test]
fn ack_marks_the_exact_need_not_the_whole_app() {
    assert!(ack("OpenCode", "OpenCode:等你选模型"));
    let set = acked_set().lock().unwrap();
    assert!(set.contains("OpenCode:等你选模型"));
    assert!(!set.contains("OpenCode:等你选别的"));
    assert!(!ack("OpenCode", ""));
}

#[test]
fn signals_parse_wait_run_err_and_expire() {
    let wait = json!({ "app": "OpenCode", "state": "wait", "text": "等你选模型", "ttl": 60 });
    let s = parse_signal("x", &wait, 10).expect("有效信号");
    assert_eq!(s.state, "wait");
    assert_eq!(s.text, "等你选模型");
    assert_eq!(s.need_id, "sig:OpenCode:等你选模型");
    assert!(parse_signal("x", &wait, 61).is_none());
    let th = parse_signal("x", &json!({ "app": "Claude Code", "state": "thinking" }), 0).unwrap();
    assert_eq!(th.state, "run");
    assert!(th.text.contains("思考中"));
    let wa = parse_signal("x", &json!({ "app": "Cursor", "state": "wait_approval", "text": "改 3 个文件" }), 0).unwrap();
    assert_eq!(wa.state, "wait");
    let dn = parse_signal("x", &json!({ "app": "Codex", "state": "done", "duration_ms": 83_000 }), 0).unwrap();
    assert_eq!(dn.state, "idle");
    assert_eq!(dn.elapsed_ms, Some(83_000));
    assert!(dn.text.contains("用时 1 分 23 秒"));
}
