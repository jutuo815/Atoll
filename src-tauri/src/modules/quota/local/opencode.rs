// OpenCode：本机 SQLite（session_v2 词元与费用，只读）。

use super::*;

// ── OpenCode：本机 SQLite ──────────────────────────────────────────────────

pub fn opencode_stats(base: &Path) -> Option<LocalStats> {
    let db = base.join(".local/share/opencode/opencode.db");
    if !db.is_file() {
        return None;
    }
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = rusqlite::Connection::open_with_flags(&db, flags).ok()?;
    let _ = conn.busy_timeout(Duration::from_millis(300));
    let mut stmt = conn
        .prepare(
            "SELECT time_created, tokens_input, tokens_output, tokens_reasoning, \
             tokens_cache_read, tokens_cache_write, cost FROM session_v2",
        )
        .ok()?;

    let rows = stmt
        .query_map([], |r| {
            let created: i64 = r.get(0).unwrap_or(0);
            let inp: i64 = r.get(1).unwrap_or(0);
            let out: i64 = r.get(2).unwrap_or(0);
            let reas: i64 = r.get(3).unwrap_or(0);
            let cr: i64 = r.get(4).unwrap_or(0);
            let cw: i64 = r.get(5).unwrap_or(0);
            let cost: f64 = r.get(6).unwrap_or(0.0);
            Ok((created, inp, out, reas, cr, cw, cost))
        })
        .ok()?;

    let mut st = LocalStats::default();
    for row in rows.flatten() {
        let (created, inp, out, reas, cr, cw, cost) = row;
        let created = normalize_ms(created);
        let toks = (inp + out + reas + cr + cw).max(0) as u64;
        if in_today(created) {
            st.today_tokens += toks;
            st.today_input += inp.max(0) as u64;
            st.today_output += out.max(0) as u64;
            st.today_reasoning += reas.max(0) as u64;
            st.today_cache_read += cr.max(0) as u64;
            st.today_cache_write += cw.max(0) as u64;
            st.today_cost += cost;
            st.today_msgs += 1;
        }
        if in_week(created) {
            st.week_tokens += toks;
            st.week_cost += cost;
            st.week_msgs += 1;
        }
        if in_month(created) {
            st.month_tokens += toks;
            st.month_cost += cost;
        }
        if in_5h_block(created) {
            st.block_tokens += toks;
            st.block_cost += cost;
        }
    }
    Some(st)
}
