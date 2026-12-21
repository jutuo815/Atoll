// 额度：读一个本地文件，不再塞示例数字。
//
// 为什么是文件而不是某个接口：这几家（Gemini 组 / Claude 组 / Flow 积分 / Colab 单位）
// 没有统一口径的余额 API，硬接一个就变成了"只对你恰好用过的那个服务有效"。
// 所以这里定死一个**很薄的中转格式**，谁有数谁往里写（自己手写、脚本写、以后接
// 各家 key 再往里喂都行），岛只负责把它变成四条电池：
//
//   %APPDATA%\atoll\quota.json
//   {
//     "items": [
//       { "name": "Gemini 组", "pct": 32, "note": "明天 09:00 重置" },
//       { "name": "Colab 单位", "pct": 48, "note": "核查于 12/20", "level": "off" }
//     ]
//   }
//
// 规则：
//   · `pct` 0-100，必填；越界夹到 0/100，`null` 就整行跳过（宁可少一行，不显示假数）
//   · `level` 可选："" | "warn" | "bad" | "off"（off = 这一行没核查到，电池灰着）
//   · 文件不在 / 解析不了 → 空态 + 说明，**不编数字**
//   · 文件能被热改：interval 30s，改完半分钟内就能看到

use serde_json::{json, Value};
use std::time::Duration;

use crate::engine::module::{Cost, Module};

struct Quota;

fn quota_path() -> std::path::PathBuf {
    crate::engine::paths::quota_file()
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
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(_) => {
                return Ok(json!({
                    "rows": [],
                    "file": path.display().to_string(),
                    "note": "还没有 quota.json —— 想让这里显示真数字，就按 README 的格式写一个",
                }))
            }
        };
        let parsed: Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(e) => {
                // 解析不了要说明白是哪一行错了，不然用户只能猜
                return Err(format!(
                    "{} 不是合法 JSON（{e}）",
                    path.file_name()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_default()
                ));
            }
        };

        let rows = rows_from(&parsed);
        if rows.is_empty() {
            return Ok(json!({
                "rows": [],
                "file": path.display().to_string(),
                "note": "quota.json 里没有可用条目：每条至少要 name 和 pct(0-100)",
            }));
        }
        Ok(json!({
            "rows": rows,
            "file": path.display().to_string(),
            "source": "本地 quota.json（自己或脚本写）",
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
}
