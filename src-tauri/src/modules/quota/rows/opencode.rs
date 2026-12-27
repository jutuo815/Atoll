// OpenCode：本地 SQLite 词元 + 多个 API Key 余额（OpenRouter 可作主百分比）。

use serde_json::{json, Value};

use super::*;

pub(crate) fn opencode_row() -> Value {
    let home = local::home_dir();
    let local_stats = local::opencode_stats(&home);

    // 收集全部已配置的 API Key 余额（不再 .or_else() 吞并其余供应商）
    let mut sub_balances: Vec<schema::SubBalance> = Vec::new();
    let mut primary_percent: Option<Value> = None;
    for prov in accounts::KEY_PROVIDERS {
        if let Some(k) = accounts::key(prov) {
            if prov == "openrouter" && primary_percent.is_none() {
                if let Some(r) = remote::key_row(prov, &k) {
                    if r["kind"] == "percent" {
                        primary_percent = Some(r);
                    }
                }
            }
            if let Some(sb) = remote::key_sub_balance(prov, &k) {
                sub_balances.push(sb);
            }
        }
    }

    if let Some(mut r) = primary_percent {
        if let Some(ref st) = local_stats {
            attach_tokens(&mut r, st);
        }
        if !sub_balances.is_empty() {
            r["sub_balances"] = json!(sub_balances.iter().map(|s| s.to_json()).collect::<Vec<_>>());
        }
        return fill_app(r, "OpenCode");
    }

    if !sub_balances.is_empty() {
        let mut items = local_stats.as_ref().map(opencode_items).unwrap_or_default();
        for sb in &sub_balances {
            items.push(stat_item(&format!("{} 余额", sb.label), sb.value.clone()));
        }
        let mut row = json!({
            "app": "OpenCode", "name": "OpenCode", "kind": "stats",
            "pct": 0, "level": "", "reset": "",
            "note": "本地词元 + API 余额",
            "items": items, "source": "本地 + API",
            "sub_balances": sub_balances.iter().map(|s| s.to_json()).collect::<Vec<_>>(),
            "can_connect": true,
        });
        if let Some(ref st) = local_stats {
            attach_tokens(&mut row, st);
        }
        return row;
    }

    match local_stats {
        Some(st) => {
            let all_zero = st.today_tokens == 0 && st.month_tokens == 0;
            let mut row = json!({
                "app": "OpenCode", "name": "OpenCode", "kind": "stats",
                "pct": 0, "level": "", "reset": "",
                "note": local_note(all_zero),
                "items": opencode_items(&st), "source": "本地词元",
                "can_connect": true,
            });
            attach_tokens(&mut row, &st);
            row
        }
        None => {
            let mut row = none_row("OpenCode", "暂无本地用量数据 · 可配置 API Key 查询余额");
            row["can_connect"] = json!(true);
            row
        }
    }
}