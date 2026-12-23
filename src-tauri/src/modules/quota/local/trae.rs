// Trae / Trae CN：本地版本探测与会话统计。

use super::*;

// ── Trae / Trae CN：本地版本探测与会话统计 ─────────────────────────────────

#[derive(Clone, Debug)]
pub struct TraeLocal {
    pub is_cn: bool,
    pub today_msgs: u64,
    pub week_msgs: u64,
}

pub fn trae_local_info(appdata: &Path) -> Option<TraeLocal> {
    let cn_dir = appdata.join("Trae CN/User/workspaceStorage");
    let intl_dir = appdata.join("Trae/User/workspaceStorage");
    let (is_cn, ws) = if cn_dir.is_dir() {
        (true, cn_dir)
    } else if intl_dir.is_dir() {
        (false, intl_dir)
    } else {
        return None;
    };
    let mut today_msgs = 0u64;
    let mut week_msgs = 0u64;
    if let Ok(entries) = std::fs::read_dir(&ws) {
        for e in entries.flatten() {
            let f = e.path().join("workspace.json");
            if f.is_file() {
                let m = file_mtime_ms(&f);
                if in_today(m) {
                    today_msgs += 1;
                }
                if in_week(m) {
                    week_msgs += 1;
                }
            }
        }
    }
    Some(TraeLocal {
        is_cn,
        today_msgs,
        week_msgs,
    })
}
