// Antigravity：本地会话与 transcript 轮次统计。

use super::*;

// ── Antigravity：本地会话目录 ──────────────────────────────────────────────

pub fn antigravity_stats(base: &Path) -> Option<LocalStats> {
    let root = base.join(".gemini/antigravity");
    if !root.is_dir() {
        return None;
    }
    let mut st = LocalStats::default();

    let conv = root.join("conversations");
    if let Ok(entries) = std::fs::read_dir(&conv) {
        for e in entries.flatten() {
            let mtime = file_mtime_ms(&e.path());
            if in_today(mtime) {
                st.today_msgs += 1;
            }
            if in_week(mtime) {
                st.week_sessions += 1;
            }
        }
    }

    let brain = root.join("brain");
    if let Ok(ids) = std::fs::read_dir(&brain) {
        for id in ids.flatten() {
            let log = id.path().join(".system_generated/logs/transcript.jsonl");
            if log.is_file() && in_today(file_mtime_ms(&log)) {
                if let Ok(text) = std::fs::read_to_string(&log) {
                    st.today_rounds += text.lines().filter(|l| !l.trim().is_empty()).count() as u64;
                }
            }
        }
    }
    Some(st)
}
