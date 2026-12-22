// 额度：真数据来自本机 Magpie 网关的 quotas.json，手工那份 quota.json 只做补充/覆盖。
//
// 为什么这么接：这几家（Kiro / Trae / 小浣熊 / Loomy / Marvis / OpenCode Go）没有统一口径的
// 余额 API，而这台机器上 Magpie 已经在轮询它们了，结果就落在一个本地文件里。岛只负责翻译：
//
//   %USERPROFILE%\.config\magpie\quotas.json     ← Magpie 自己写（provider/user 为键）
//   %APPDATA%\atoll\quota.json                   ← 手工补：没有 provider 的（比如 Colab 单位）
//
//   {
//     "magpie": true,                  // 不想吃网关的数就写 false
//     "items": [
//       { "name": "Colab 单位", "pct": 48, "note": "核查于 12/20", "level": "off" }
//     ]
//   }
//
// 规则：
//   · `pct` 0-100，**表示还剩多少**；越界夹到 0/100，`null` 就整行跳过（宁可少一行，不显示假数）
//   · `level` 可选："" | "warn" | "bad" | "off"（off = 这一行没核查到，电池灰着）
//   · 网关那份里，同一个 provider 有多个账号时只留**最紧的那个**（剩得最少），note 里带账号
//   · 两份都没有 → 空态 + 说明，**不编数字**；文件能被热改：interval 30s

use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::engine::module::{Cost, Module};

pub type CfgHandle = Arc<Mutex<crate::engine::config::Config>>;

struct Quota {
    cfg: CfgHandle,
}

/// 千分位整数：3080 → "3,080"
fn with_commas(n: i64) -> String {
    let neg = n < 0;
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if neg {
        format!("-{out}")
    } else {
        out
    }
}

/// note 里的数字格式：大数用千分位/「万」，别把 10000000 原样甩出来。
///   10000000 → "1,000万"；3080 → "3,080"；2244.98 → "2,244.98"；0.5 → "0.5"
fn fmt_num(f: f64) -> String {
    let abs = f.abs();
    if abs >= 10_000_000.0 {
        let w = f / 10_000.0;
        if (w - w.round()).abs() < 0.05 {
            format!("{}万", with_commas(w.round() as i64))
        } else {
            format!("{w:.1}万")
        }
    } else if abs >= 1000.0 {
        let r = f.round();
        if (f - r).abs() < 0.005 {
            with_commas(r as i64)
        } else {
            let int = f.trunc() as i64;
            let frac = format!("{:.2}", (f - f.trunc()).abs());
            let frac = frac.trim_start_matches('0').trim_end_matches('0');
            format!("{}{}", with_commas(int), frac)
        }
    } else if (f - f.round()).abs() < 0.01 {
        format!("{}", f.round() as i64)
    } else {
        format!("{f:.1}")
    }
}

/// 账号脱敏：邮箱留前两位 + ***@域名；手机号等长数字留前 3 后 2；其余只留首字。
/// 额度页经常直接显示 Magpie 里的登录账号，投屏/截图时容易把邮箱手机号一起带出去。
fn mask_user(user: &str) -> String {
    let u = user.trim();
    if u.is_empty() {
        return String::new();
    }
    if let Some((name, domain)) = u.split_once('@') {
        let keep: String = name.chars().take(2).collect();
        return format!("{keep}***@{domain}");
    }
    let chars: Vec<char> = u.chars().collect();
    let all_digits = chars.iter().all(|c| c.is_ascii_digit());
    if all_digits && chars.len() >= 5 {
        let head: String = chars.iter().take(3).collect();
        let tail: String = chars.iter().skip(chars.len() - 2).collect();
        return format!("{head}***{tail}");
    }
    let first = chars.first().map(|c| c.to_string()).unwrap_or_default();
    format!("{first}***")
}

fn quota_path() -> std::path::PathBuf {
    crate::engine::paths::quota_file()
}

/// Magpie 网关的额度快照（它是这台机器上唯一在轮询各家额度的地方）
fn magpie_path() -> Option<std::path::PathBuf> {
    let home = std::env::var("USERPROFILE")
        .ok()
        .or_else(|| std::env::var("HOME").ok())?;
    Some(
        std::path::PathBuf::from(home)
            .join(".config")
            .join("magpie")
            .join("quotas.json"),
    )
}

/// "2026-12-24T19:30:27Z" → "12/24"，取不出就空串
fn short_day(s: &str) -> String {
    let b = s.as_bytes();
    if b.len() >= 10 && b[4] == b'-' && b[7] == b'-' {
        let m = &s[5..7];
        let d = &s[8..10];
        let m: u32 = m.parse().unwrap_or(0);
        let d: u32 = d.parse().unwrap_or(0);
        if m > 0 && d > 0 {
            return format!("{m}/{d}");
        }
    }
    String::new()
}

fn level_of(pct: f64) -> &'static str {
    if pct <= 10.0 {
        "bad"
    } else if pct <= 25.0 {
        "warn"
    } else {
        ""
    }
}

/// 从 Magpie 的 quotas.json 翻译成岛的 rows。
///
/// 每家取**第一个有 limit 的 window**（Kiro 的 Credits、Loomy 的积分合计、Marvis 的令牌量…）；
/// 没有 limit 的（OpenCode Go 只报 used）算不出百分比，跳过——不猜。
/// `mask` 为 true 时对账号脱敏（隐私模式）
fn rows_from_magpie(v: &Value, mask: bool) -> Vec<Value> {
    let Some(map) = v.as_object() else {
        return Vec::new();
    };

    let mut by_name: std::collections::BTreeMap<String, Vec<Value>> =
        std::collections::BTreeMap::new();

    for entry in map.values() {
        let Some(q) = entry.get("quota") else { continue };
        let name = q
            .get("name")
            .and_then(|x| x.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        let user = q.get("user").and_then(|x| x.as_str()).unwrap_or("");

        let Some(windows) = q.get("windows").and_then(|x| x.as_array()) else {
            continue;
        };
        // 优先有 limit 的窗口；limit 为 0 的等于没上限，算不了
        let win = windows.iter().find(|w| {
            w.get("limit").and_then(|x| x.as_f64()).unwrap_or(0.0) > 0.0
                && w.get("used").and_then(|x| x.as_f64()).is_some()
        });
        let Some(w) = win else { continue };

        let limit = w.get("limit").and_then(|x| x.as_f64()).unwrap_or(0.0);
        let used = w.get("used").and_then(|x| x.as_f64()).unwrap_or(0.0);
        if limit <= 0.0 {
            continue;
        }
        let pct = (100.0 - used / limit * 100.0).clamp(0.0, 100.0);
        let unit = w.get("unit").and_then(|x| x.as_str()).unwrap_or("");
        let wname = w.get("name").and_then(|x| x.as_str()).unwrap_or("");
        let reset = w
            .get("resetsAt")
            .and_then(|x| x.as_str())
            .map(short_day)
            .unwrap_or_default();

        let mut note = format!("{} / {} {}", fmt_num(used), fmt_num(limit), unit);
        if !reset.is_empty() {
            note.push_str(&format!(" · {reset} 重置"));
        }
        if !user.is_empty() {
            let shown = if mask { mask_user(user) } else { user.to_string() };
            note.push_str(&format!(" · {shown}"));
        }

        let shown_user = if user.is_empty() {
            String::new()
        } else if mask {
            mask_user(user)
        } else {
            user.to_string()
        };
        let row = json!({
            "name": name,
            "pct": pct.round() as i64,
            "note": note.trim(),
            "level": level_of(pct),
            "reset": reset,
            "win": wname,
            "account": shown_user,
        });
        // 同名 provider 多账号：全部留着（前端折叠展开），主行取剩得最少的那个
        by_name.entry(name).or_default().push(row);
    }

    let mut rows: Vec<Value> = Vec::new();
    for (_name, mut accounts) in by_name {
        accounts.sort_by_key(|r| r.get("pct").and_then(|x| x.as_i64()).unwrap_or(100));
        let mut primary = accounts[0].clone();
        if accounts.len() > 1 {
            let list: Vec<Value> = accounts
                .iter()
                .map(|a| {
                    json!({
                        "pct": a.get("pct").cloned().unwrap_or(Value::from(100)),
                        "note": a.get("note").cloned().unwrap_or(Value::from("")),
                        "account": a.get("account").cloned().unwrap_or(Value::from("")),
                        "level": a.get("level").cloned().unwrap_or(Value::from("")),
                    })
                })
                .collect();
            primary["accounts"] = Value::Array(list);
            primary["accounts_count"] = Value::from(accounts.len());
        }
        rows.push(primary);
    }
    // 剩得少的排前面：长条上第一行就是最紧的那家
    rows.sort_by_key(|r| r.get("pct").and_then(|x| x.as_i64()).unwrap_or(100));
    rows
}

/* ── 趋势：消耗速率与剩余可用天数估算 ─────────────────────────────
 * 数据落在 %APPDATA%\atoll\quota-history.json（本机，30s 采样一次，保留 48h）。
 * 只有跨度 ≥ 15 分钟、且确实在消耗时才给估算；样本不够就返回 null，绝不编。 */
fn history_path() -> std::path::PathBuf {
    quota_path().with_file_name("quota-history.json")
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn load_history() -> Vec<Value> {
    let p = history_path();
    std::fs::read_to_string(&p)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
}

fn save_history(hist: &[Value]) {
    let p = history_path();
    if let Ok(text) = serde_json::to_string(hist) {
        let _ = std::fs::write(&p, text);
    }
}

/// 从历史样本算 (每天消耗百分点, 剩余可用天数)。`name` 当前 pct=current。
/// 只取最近 24h 内最早的一个样本作为基准；跨度 < 15 分钟或没在消耗 → None。
fn trend_for(name: &str, current: f64, hist: &[Value], now: u64) -> Option<(f64, f64)> {
    let day_ago = now.saturating_sub(24 * 3600 * 1000);
    let mut base: Option<(u64, f64)> = None;
    for s in hist {
        let t = s.get("t").and_then(|x| x.as_u64()).unwrap_or(0);
        if t < day_ago || t > now {
            continue;
        }
        if s.get("name").and_then(|x| x.as_str()) != Some(name) {
            continue;
        }
        let Some(p) = s.get("pct").and_then(|x| x.as_f64()) else {
            continue;
        };
        // 重置后 pct 会跳高：只采纳不高于当前的基准（持续下降段）
        if p + 0.5 < current {
            continue;
        }
        if base.map(|(bt, _)| t < bt).unwrap_or(true) {
            base = Some((t, p));
        }
    }
    let (bt, bp) = base?;
    let dt_h = (now.saturating_sub(bt)) as f64 / 3_600_000.0;
    if dt_h < 0.25 {
        return None;
    }
    let consumed = bp - current;
    if consumed <= 0.5 {
        return None;
    }
    let rate_day = consumed / (dt_h / 24.0);
    if rate_day <= 0.01 {
        return None;
    }
    let days = (current / rate_day).max(0.0);
    Some(((rate_day * 10.0).round() / 10.0, (days * 10.0).round() / 10.0))
}

fn fmt_days(days: f64) -> String {
    if days >= 999.0 {
        "999+".into()
    } else if days >= 0.1 {
        format!("{days:.1}")
    } else {
        "<0.1".into()
    }
}

/// 给 rows 补上趋势字段，并把当前样本写进历史（最多留 48h）
fn annotate_trends(rows: &mut [Value]) {
    let now = now_ms();
    let mut hist = load_history();
    let cutoff = now.saturating_sub(48 * 3600 * 1000);
    hist.retain(|s| s.get("t").and_then(|x| x.as_u64()).unwrap_or(0) >= cutoff);

    for r in rows.iter_mut() {
        if r.get("level").and_then(|x| x.as_str()) == Some("off") {
            continue;
        }
        let name = r.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
        let pct = r.get("pct").and_then(|x| x.as_f64()).unwrap_or(0.0);
        if name.is_empty() {
            continue;
        }
        if let Some((rate, days)) = trend_for(&name, pct, &hist, now) {
            r["rate_day"] = json!(rate);
            r["days_left"] = json!(days);
            r["trend"] = json!(format!("约 {} 天用完", fmt_days(days)));
        }
    }

    for r in rows.iter() {
        if r.get("level").and_then(|x| x.as_str()) == Some("off") {
            continue;
        }
        let name = r.get("name").cloned().unwrap_or(Value::Null);
        let pct = r.get("pct").cloned().unwrap_or(Value::Null);
        if name.is_null() || pct.is_null() {
            continue;
        }
        hist.push(json!({ "t": now, "name": name, "pct": pct }));
    }
    if hist.len() > 4000 {
        let drop = hist.len() - 4000;
        hist.drain(0..drop);
    }
    save_history(&hist);
}

/// 从任意 JSON 里取 rows：既认 `{"items":[...]}`，也认裸数组
fn rows_from(v: &Value) -> Vec<Value> {
    let arr = v
        .get("items")
        .and_then(|x| x.as_array())
        .or_else(|| v.as_array())
        .cloned()
        .unwrap_or_default();

    let mut out = Vec::new();
    for item in arr {
        let name = item
            .get("name")
            .and_then(|x| x.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let pct = item.get("pct").and_then(|x| x.as_f64());
        let (name, pct) = match (name, pct) {
            (Some(n), Some(p)) => (n, p),
            _ => continue,
        };
        let pct_i = pct.clamp(0.0, 100.0).round() as i64;
        // 显式 level（含 off）优先；没写或不认识的一律按剩余百分比自动推导，
        // 和网关那份用同一套 level_of（≤10 红 / ≤25 琥珀），前端不用再补算。
        let level = match item.get("level").and_then(|x| x.as_str()) {
            Some("off") => "off",
            Some("warn") | Some("bad") => item.get("level").and_then(|x| x.as_str()).unwrap(),
            _ => level_of(pct_i as f64),
        };
        out.push(json!({
            "name": name,
            "pct": pct_i,
            "note": item.get("note").and_then(|x| x.as_str()).unwrap_or("").trim(),
            "level": level,
            "reset": item.get("reset").and_then(|x| x.as_str()).unwrap_or(""),
        }));
    }
    out
}

fn agent_aliases(agent: &str) -> Vec<String> {
    let a = agent.trim().to_lowercase();
    let mut out = vec![a.clone()];
    let extra: &[&str] = match a.as_str() {
        "antigravity" | "gemini" => &["gemini", "google", "antigravity"],
        "claude" | "claude code" => &["claude", "anthropic"],
        "codex" => &["codex", "openai", "chatgpt"],
        "cursor" => &["cursor"],
        "opencode" => &["opencode", "open code"],
        "doubao" | "豆包" => &["doubao", "豆包"],
        "muse" => &["muse"],
        _ => &[],
    };
    for x in extra {
        let s = x.to_string();
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// 额度行（provider 名称）是否属于当前上岛的 Agent；大小写、空格与常见别名容错。
fn row_matches_active(name: &str, active: &[String]) -> bool {
    let p = name.trim().to_lowercase();
    if p.is_empty() {
        return false;
    }
    active
        .iter()
        .any(|ag| agent_aliases(ag).iter().any(|alias| p.contains(alias)))
}

impl Module for Quota {
    fn id(&self) -> &'static str {
        "quota"
    }
    fn title(&self) -> &'static str {
        "额度"
    }
    fn interval(&self) -> Duration {
        Duration::from_secs(30)
    }
    fn cost(&self) -> Cost {
        Cost::THREAD
    }

    fn fetch(&self) -> Result<Value, String> {
        let path = quota_path();
        let file = path.display().to_string();
        let active = crate::modules::agents::active_agents();
        if active.is_empty() {
            return Ok(json!({
                "rows": [],
                "file": file,
                "source": "",
            }));
        }

        // ① 手工那份：先读，因为里面可能写着 "magpie": false（不想吃网关的数）
        let mut manual = Vec::new();
        let mut want_magpie = true;
        let mut manual_err: Option<String> = None;
        if let Ok(text) = std::fs::read_to_string(&path) {
            match serde_json::from_str::<Value>(&text) {
                Ok(v) => {
                    if let Some(b) = v.get("magpie").and_then(|x| x.as_bool()) {
                        want_magpie = b;
                    }
                    manual = rows_from(&v);
                }
                Err(e) => manual_err = Some(format!("quota.json 不是合法 JSON（{e}）")),
            }
        }

        // ② 网关那份：Magpie 已经在轮询各家额度，直接翻译它的结果
        let mask = self
            .cfg
            .lock()
            .map(|c| c.privacy)
            .unwrap_or(true);
        let mut rows = Vec::new();
        let mut src = Vec::new();
        if want_magpie {
            if let Some(mp) = magpie_path() {
                if let Ok(text) = std::fs::read_to_string(&mp) {
                    if let Ok(v) = serde_json::from_str::<Value>(&text) {
                        let mut got = rows_from_magpie(&v, mask);
                        got.retain(|r| {
                            row_matches_active(
                                r.get("name").and_then(|x| x.as_str()).unwrap_or(""),
                                &active,
                            )
                        });
                        if !got.is_empty() {
                            rows.extend(got);
                            src.push("Magpie 网关");
                        }
                    }
                }
            }
        }
        if !manual.is_empty() {
            manual.retain(|r| {
                row_matches_active(
                    r.get("name").and_then(|x| x.as_str()).unwrap_or(""),
                    &active,
                )
            });
            if !manual.is_empty() {
                rows.extend(manual);
                src.push("quota.json");
            }
        }

        if let Some(e) = manual_err {
            // 手工文件坏了不该让整块额度变红：网关的数照给，问题写进 note。
            // （真返回 Err 的话 store 会保留「上一次的好数据」，看起来像数字卡住了）
            let mut out = json!({
                "rows": rows,
                "file": file,
                "source": src.join(" + "),
            });
            out["note"] = json!(e);
            return Ok(out);
        }

        annotate_trends(&mut rows);
        if rows.is_empty() {
            return Ok(json!({
                "rows": [],
                "file": file,
                "note": "暂无数据",
            }));
        }

        Ok(json!({
            "rows": rows,
            "file": file,
            "source": src.join(" + "),
        }))
    }
}

pub fn module(cfg: CfgHandle) -> Box<dyn Module> {
    Box::new(Quota { cfg })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_items_object_and_bare_array() {
        let a = rows_from(&json!({"items":[{"name":"A","pct":32.4,"note":"n"}]}));
        assert_eq!(a.len(), 1);
        assert_eq!(a[0]["pct"], 32, "四舍五入到整数");

        let b = rows_from(&json!([{"name":"B","pct":8}]));
        assert_eq!(b.len(), 1);
        assert_eq!(b[0]["level"], "bad", "没写 level 时按剩余百分比自动推导");

        let c = rows_from(&json!([{"name":"C","pct":60}]));
        assert_eq!(c[0]["level"], "", "充足时没有告警级别");

        let d = rows_from(&json!([{"name":"D","pct":20,"level":"off"}]));
        assert_eq!(d[0]["level"], "off", "显式 off 保留");
    }

    #[test]
    fn numbers_in_note_are_compact() {
        assert_eq!(fmt_num(10_000_000.0), "1,000万");
        assert_eq!(fmt_num(3080.0), "3,080");
        assert_eq!(fmt_num(2244.98), "2,244.98");
        assert_eq!(fmt_num(0.5), "0.5");
        assert_eq!(fmt_num(12.0), "12");
    }

    #[test]
    fn user_accounts_are_masked_by_default() {
        assert_eq!(mask_user("jutuo@qq.com"), "ju***@qq.com");
        assert_eq!(mask_user("18600001111"), "186***11");
        assert_eq!(mask_user("星耀"), "星***");
        assert_eq!(mask_user(""), "");
    }

    #[test]
    fn clamps_and_skips_broken_rows() {
        let rows = rows_from(&json!({"items":[
            {"name":"低","pct":-5},
            {"name":"高","pct":140},
            {"name":"缺 pct"},
            {"pct":30},
            {"name":"  ","pct":30}
        ]}));
        assert_eq!(rows.len(), 2, "只有两条是完整的");
        assert_eq!(rows[0]["pct"], 0);
        assert_eq!(rows[1]["pct"], 100);
    }

    #[test]
    fn level_only_accepts_known_values() {
        let rows = rows_from(&json!({"items":[
            {"name":"A","pct":10,"level":"bad"},
            {"name":"B","pct":10,"level":"紫色"}
        ]}));
        assert_eq!(rows[0]["level"], "bad");
        assert_eq!(rows[1]["level"], "bad", "不认识的 level 不透传，按 pct 推导");
    }

    #[test]
    fn magpie_rows_use_remaining_pct_and_skip_no_limit() {
        let v = json!({
            "kiro/x": {"quota": {"provider":"kiro","name":"Kiro","user":"a@b",
                "windows":[{"name":"Credits","used":25,"limit":50,"unit":"credits","resetsAt":"2027-01-01T00:00:00Z"}]}},
            "opencode-go/y": {"quota": {"provider":"opencode-go","name":"OpenCode Go",
                "windows":[{"name":"5 hours","used":80},{"name":"Month","used":80}]}},
            "trae-cn/z": {"quota": {"provider":"trae-cn","name":"Trae","user":"星耀",
                "windows":[{"name":"Tokens","used":3080.0,"limit":3850,"unit":"tokens"}]}}
        });
        let rows = rows_from_magpie(&v, true);
        assert_eq!(rows.len(), 2, "没有 limit 的那家算不出百分比，跳过");
        // 按剩得少的排前面：Trae 剩 20%，Kiro 剩 50%
        assert_eq!(rows[0]["name"], "Trae");
        assert_eq!(rows[0]["pct"], 20);
        assert_eq!(rows[1]["pct"], 50);
        assert_eq!(rows[1]["reset"], "1/1", "2027-01-01 → 1/1");
        let note0 = rows[0]["note"].as_str().unwrap();
        assert!(note0.contains("3,080 / 3,850 tokens"), "数字紧凑格式：{note0}");
        assert!(!note0.contains("星耀"), "默认脱敏，不能把账号原样写进 note：{note0}");
        let note1 = rows[1]["note"].as_str().unwrap();
        assert!(note1.contains("a***@b") || note1.contains("a@b"), "实际：{note1}");

        // 关掉隐私模式才显示原账号
        let raw = rows_from_magpie(&v, false);
        assert!(raw[0]["note"].as_str().unwrap().contains("星耀"));
    }

    #[test]
    fn magpie_folds_multiple_accounts_with_worst_primary() {
        let v = json!({
            "loomy/a": {"quota": {"name":"Loomy","user":"186",
                "windows":[{"name":"积分合计","used":0,"limit":4659,"unit":"credits"}]}},
            "loomy/b": {"quota": {"name":"Loomy","user":"199",
                "windows":[{"name":"积分合计","used":4000,"limit":4659,"unit":"credits"}]}}
        });
        let rows = rows_from_magpie(&v, true);
        assert_eq!(rows.len(), 1, "同名 provider 主行只留一行");
        assert_eq!(rows[0]["pct"], 14);
        let note = rows[0]["note"].as_str().unwrap();
        assert!(note.contains("1***"), "手机号脱敏后只留首位：{note}");
        assert!(!note.contains(" · 199"), "不能原样出现账号：{note}");
        // 多账号折叠：其它账号全部保留在 accounts 里
        assert_eq!(rows[0]["accounts_count"], 2);
        let accounts = rows[0]["accounts"].as_array().unwrap();
        assert_eq!(accounts.len(), 2);
        assert_eq!(accounts[0]["pct"], 14);
        assert_eq!(accounts[1]["pct"], 100);
    }

    #[test]
    fn trend_estimates_days_left_from_history() {
        let now = 100_000_000u64;
        let hour = 3_600_000u64;
        let hist = vec![
            json!({"t": now - 10 * hour, "name": "Kiro", "pct": 40.0}),
            json!({"t": now - 2 * hour, "name": "Kiro", "pct": 25.0}),
            json!({"t": now - 2 * hour, "name": "Trae", "pct": 100.0}),
        ];
        // 10 小时掉了 20 个点 → 每天 48 个点；剩 20 个点 → 约 0.42 天
        let (rate, days) = trend_for("Kiro", 20.0, &hist, now).expect("应该有趋势");
        assert!((rate - 48.0).abs() < 0.2, "rate={rate}");
        assert!((days - 20.0 / 48.0).abs() < 0.05, "days={days}");
        // 没消耗 / 样本太短 / 重置跳高 都不估
        assert!(trend_for("Trae", 100.0, &hist, now).is_none());
        assert!(trend_for("Kiro", 20.0, &hist, now - 10 * hour + 10 * 60_000).is_none());
        assert!(trend_for("Kiro", 90.0, &hist, now).is_none());
    }

    #[test]
    fn provider_filter_follows_active_agents_with_aliases() {
        let active = vec!["OpenCode".to_string(), "Claude Code".to_string()];
        assert!(row_matches_active("OpenCode Go", &active));
        assert!(row_matches_active("  opencode-go ", &active));
        assert!(row_matches_active("Claude", &active));
        assert!(row_matches_active("Anthropic Claude", &active));
        assert!(!row_matches_active("Kiro", &active));
        assert!(!row_matches_active("Trae", &active));

        let ag = vec!["Antigravity".to_string()];
        assert!(row_matches_active("Gemini", &ag));
        assert!(row_matches_active("Google AI", &ag));
        assert!(row_matches_active("Antigravity", &ag));
        assert!(!row_matches_active("OpenAI", &ag));

        let codex = vec!["Codex".to_string()];
        assert!(row_matches_active("OpenAI Codex", &codex));
        assert!(row_matches_active("ChatGPT", &codex));
        assert!(!row_matches_active("Claude", &codex));

        let gemini = vec!["Gemini".to_string()];
        assert!(row_matches_active("Google Gemini", &gemini));
        let doubao = vec!["豆包".to_string()];
        assert!(row_matches_active("豆包", &doubao));
        assert!(row_matches_active("Doubao Pro", &doubao));
        assert!(!row_matches_active("Kiro", &doubao));
        assert!(!row_matches_active("Claude", &[]));
    }

    #[test]
    fn magpie_levels_follow_remaining_pct() {
        assert_eq!(level_of(100.0), "");
        assert_eq!(level_of(25.0), "warn");
        assert_eq!(level_of(10.0), "bad");
        assert_eq!(short_day("2026-12-24T19:30:27Z"), "12/24");
        assert_eq!(short_day("乱码"), "");
    }
}
