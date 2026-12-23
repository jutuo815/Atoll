// Trae / Trae CN：账号 cookie 查月度额度，未连接时回退本地工作区统计。

use serde_json::{json, Value};

use super::*;

pub(crate) fn trae_row(app: &str) -> Value {
    let local_info = local::appdata_dir().and_then(|a| local::trae_local_info(&a));
    let pref_prov = if app.eq_ignore_ascii_case("Trae CN") || local_info.as_ref().map(|t| t.is_cn).unwrap_or(false) {
        "trae_cn"
    } else {
        "trae"
    };
    if let Some(c) = accounts::login_cookie(pref_prov)
        .or_else(|| accounts::login_cookie("trae"))
        .or_else(|| accounts::login_cookie("trae_cn"))
    {
        if let Some(r) = remote::login_row(pref_prov, &c) {
            return fill_app(r, app);
        }
    }
    if let Some(t) = local_info {
        let ver = if t.is_cn { "Trae CN" } else { "Trae" };
        return json!({
            "app": app, "name": app, "kind": "stats",
            "pct": 0, "level": "", "reset": "",
            "note": format!("{ver} · 连接账号查看月度积分"),
            "items": [
                stat_item("今日工作区", format!("{}", t.today_msgs)),
                stat_item("本周工作区", format!("{}", t.week_msgs)),
            ],
            "source": "本地统计",
            "can_connect": true,
        });
    }
    none_row(app, "连接 Trae 账号以查看月度额度与积分")
}