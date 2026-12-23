// Antigravity：本机 language_server（local_daemon）→ agy CLI → 本地会话统计。

use serde_json::{json, Value};

use super::*;

fn mark_local_daemon(row: &mut Value) {
    if row.get("reading").is_none() {
        attach_reading(row, Source::LocalDaemon, Confidence::Exact, crate::engine::clock::unix_ms());
    } else {
        row["reading"]["source"] = json!("local_daemon");
    }
}

pub(crate) fn antigravity_row(app: &str) -> Value {
    let home = local::home_dir();
    let local_st = local::antigravity_stats(&home);

    // 1) 首选：直连本机 Antigravity language_server（桌面端在跑即可，免 CLI、毫秒级）
    if let Some(mut r) = remote::antigravity_ls_row() {
        mark_local_daemon(&mut r);
        if let Some(ref st) = local_st {
            attach_tokens(&mut r, st);
        }
        return fill_app(r, app);
    }
    // 2) 备用：官方 agy CLI
    if let Some(mut r) = remote::antigravity_cli_row() {
        mark_local_daemon(&mut r);
        if let Some(ref st) = local_st {
            attach_tokens(&mut r, st);
        }
        return fill_app(r, app);
    }
    // 兜底：保留诚实提示，若本机有会话轮次也一并附带说明
    if let Some(st) = local_st {
        if st.today_msgs > 0 || st.today_rounds > 0 || st.week_sessions > 0 {
            let mut row = json!({
                "app": app, "name": app, "kind": "stats",
                "pct": 0, "level": "", "reset": "",
                "note": "未检测到 agy CLI · 仅显示本地对话活跃度",
                "items": [
                    stat_item("今日会话", format!("{}", st.today_msgs)),
                    stat_item("今日轮次", format!("{}", st.today_rounds)),
                    stat_item("本周会话", format!("{}", st.week_sessions)),
                ],
                "source": "本地会话",
            });
            attach_tokens(&mut row, &st);
            return row;
        }
    }
    none_row(app, "需安装并登录官方 agy CLI 以读取 5h / 周额度")
}