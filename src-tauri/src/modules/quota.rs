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
use std::time::Duration;

use crate::engine::module::{Cost, Module};

struct Quota;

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
fn rows_from_magpie(v: &Value) -> Vec<Value> {
    let Some(map) = v.as_object() else {
        return Vec::new();
    };

    let mut best: std::collections::BTreeMap<String, Value> = std::collections::BTreeMap::new();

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

        // used 可能是小数（trae 那种 2244.98），整数就不带小数点
        let num = |f: f64| {
            if (f - f.round()).abs() < 0.01 {
                format!("{}", f.round() as i64)
            } else {
                format!("{f:.1}")
            }
        };
        let mut note = format!("{} / {} {}", num(used), num(limit), unit);
        if !reset.is_empty() {
            note.push_str(&format!(" · {reset} 重置"));
        }
        if !user.is_empty() {
            note.push_str(&format!(" · {user}"));
        }

        let row = json!({
            "name": name,
            "pct": pct.round() as i64,
            "note": note.trim(),
            "level": level_of(pct),
            "reset": reset,
            "win": wname,
        });

        // 同名 provider 多账号：只留剩得最少的那个（最该被看见的）
        let keep = match best.get(&name) {
            Some(old) => old.get("pct").and_then(|x| x.as_i64()).unwrap_or(100)
                > pct.round() as i64,
            None => true,
        };
        if keep {
            best.insert(name, row);
        }
    }

    let mut rows: Vec<Value> = best.into_values().collect();
    // 剩得少的排前面：长条上第一行就是最紧的那家
    rows.sort_by_key(|r| r.get("pct").and_then(|x| x.as_i64()).unwrap_or(100));
    rows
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
        let level = match item.get("level").and_then(|x| x.as_str()) {
            Some("warn") | Some("bad") | Some("off") => {
                item.get("level").and_then(|x| x.as_str()).unwrap()
            }
            _ => "",
        };
        out.push(json!({
            "name": name,
            "pct": pct.clamp(0.0, 100.0).round() as i64,
            "note": item.get("note").and_then(|x| x.as_str()).unwrap_or("").trim(),
            "level": level,
            "reset": item.get("reset").and_then(|x| x.as_str()).unwrap_or(""),
        }));
    }
    out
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
        let mut rows = Vec::new();
        let mut src = Vec::new();
        if want_magpie {
            if let Some(mp) = magpie_path() {
                if let Ok(text) = std::fs::read_to_string(&mp) {
                    if let Ok(v) = serde_json::from_str::<Value>(&text) {
                        let got = rows_from_magpie(&v);
                        if !got.is_empty() {
                            rows.extend(got);
                            src.push("Magpie 网关");
                        }
                    }
                }
            }
        }
        if !manual.is_empty() {
            rows.extend(manual);
            src.push("quota.json");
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

        if rows.is_empty() {
            return Ok(json!({
                "rows": [],
                "file": file,
                "note": "没读到额度：Magpie 的 ~/.config/magpie/quotas.json 和 %APPDATA%\\atoll\\quota.json 都是空的",
            }));
        }

        Ok(json!({
            "rows": rows,
            "file": file,
            "source": src.join(" + "),
        }))
    }
}

pub fn module() -> Box<dyn Module> {
    Box::new(Quota)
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
        assert_eq!(b[0]["level"], "", "没写 level 就是空串");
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
        assert_eq!(rows[1]["level"], "", "不认识的 level 不能原样透给前端");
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
        let rows = rows_from_magpie(&v);
        assert_eq!(rows.len(), 2, "没有 limit 的那家算不出百分比，跳过");
        // 按剩得少的排前面：Trae 剩 20%，Kiro 剩 50%
        assert_eq!(rows[0]["name"], "Trae");
        assert_eq!(rows[0]["pct"], 20);
        assert_eq!(rows[1]["pct"], 50);
        assert_eq!(rows[1]["reset"], "1/1", "2027-01-01 → 1/1");
        assert!(rows[0]["note"].as_str().unwrap().contains("3080 / 3850 tokens"));
    }

    #[test]
    fn magpie_keeps_only_the_tightest_account_of_one_provider() {
        let v = json!({
            "loomy/a": {"quota": {"name":"Loomy","user":"186",
                "windows":[{"name":"积分合计","used":0,"limit":4659,"unit":"credits"}]}},
            "loomy/b": {"quota": {"name":"Loomy","user":"199",
                "windows":[{"name":"积分合计","used":4000,"limit":4659,"unit":"credits"}]}}
        });
        let rows = rows_from_magpie(&v);
        assert_eq!(rows.len(), 1, "同名 provider 只留一行");
        assert_eq!(rows[0]["pct"], 14);
        assert!(rows[0]["note"].as_str().unwrap().contains("199"));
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
