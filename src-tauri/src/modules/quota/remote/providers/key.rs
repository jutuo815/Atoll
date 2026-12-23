use serde_json::Value;
use super::super::common::*;
use crate::modules::quota::accounts;
use crate::modules::quota::schema::{CreditQuota, SubBalance};
fn openrouter_row(v: &Value) -> Option<Value> {
    let total = f64_at(v, "/data/total_credits")?;
    let usage = f64_at(v, "/data/total_usage").unwrap_or(0.0);
    let remaining = (total - usage).max(0.0);
    let credit = CreditQuota {
        unit: "USD".into(),
        label: "OpenRouter 余额".into(),
        used: usage,
        limit: if total > 0.0 { Some(total) } else { None },
        remaining: Some(remaining),
        ..Default::default()
    };
    if total > 0.0 {
        let pct = (remaining / total * 100.0).clamp(0.0, 100.0);
        let mut row = percent_row(
            pct.round() as i64,
            String::new(),
            &format!("剩余 ${remaining:.2} · 已用 ${usage:.2}"),
            "API Key",
        );
        row["credits"] = credit.to_json();
        Some(row)
    } else {
        let mut row = stats_row(
            vec![
                item("剩余", &format!("${remaining:.2}")),
                item("总额", &format!("${total:.2}")),
            ],
            &format!("剩余 ${remaining:.2}"),
            "API Key",
        );
        row["credits"] = credit.to_json();
        Some(row)
    }
}

fn currency_symbol(currency: &str) -> &'static str {
    if currency.eq_ignore_ascii_case("USD") {
        "$"
    } else {
        "¥"
    }
}

fn deepseek_row(v: &Value) -> Option<Value> {
    let info = v.pointer("/balance_infos/0")?;
    let balance = info
        .get("total_balance")
        .and_then(|x| x.as_f64())
        .or_else(|| info.get("total_balance").and_then(|x| x.as_str()?.parse::<f64>().ok()))?;
    let currency = info.get("currency").and_then(|x| x.as_str()).unwrap_or("CNY");
    let sym = currency_symbol(currency);
    Some(stats_row(
        vec![item("DeepSeek 余额", &format!("{sym}{balance:.2}"))],
        &format!("DeepSeek 余额 {sym}{balance:.2}"),
        "API Key",
    ))
}

fn siliconflow_row(v: &Value) -> Option<Value> {
    let balance = f64_at(v, "/data/balance").or_else(|| f64_at(v, "/data/totalBalance"))?;
    Some(stats_row(
        vec![item("硅基流动余额", &format!("¥{balance:.2}"))],
        &format!("硅基流动余额 ¥{balance:.2}"),
        "API Key",
    ))
}

fn moonshot_row(v: &Value) -> Option<Value> {
    let balance = f64_at(v, "/data/available_balance").or_else(|| f64_at(v, "/data/cash_balance"))?;
    Some(stats_row(
        vec![item("Moonshot 余额", &format!("¥{balance:.2}"))],
        &format!("Moonshot 余额 ¥{balance:.2}"),
        "API Key",
    ))
}

fn zhipu_row(v: &Value) -> Option<Value> {
    let balance = f64_at(v, "/data/balance")
        .or_else(|| f64_at(v, "/balance"))
        .or_else(|| f64_at(v, "/data/available_balance"))?;
    Some(stats_row(
        vec![item("智谱余额", &format!("¥{balance:.2}"))],
        &format!("智谱余额 ¥{balance:.2}"),
        "API Key",
    ))
}

fn minimax_row(v: &Value) -> Option<Value> {
    let balance = f64_at(v, "/data/balance")
        .or_else(|| f64_at(v, "/balance"))
        .or_else(|| f64_at(v, "/data/available_balance"))?;
    Some(stats_row(
        vec![item("MiniMax 余额", &format!("¥{balance:.2}"))],
        &format!("MiniMax 余额 ¥{balance:.2}"),
        "API Key",
    ))
}

/// One-API / New-API 中转站余额：优先 OpenAI 兼容账单接口，其次 New-API 令牌用量接口。
pub fn relay_row(base: &str, key: &str) -> Result<Value, String> {
    let base = base.trim().trim_end_matches('/');
    // 1) New-API：/api/usage/token（Bearer sk-… 可直接查令牌剩余额度）
    if let Ok(v) = http_get(&format!("{base}/api/usage/token"), Some(key), None, &[]) {
        if let Some(data) = v.get("data").filter(|d| d.is_object()) {
            let avail = data
                .get("total_available")
                .and_then(|x| x.as_f64())
                .or_else(|| data.get("total_available").and_then(|x| x.as_str()?.parse().ok()));
            if let Some(avail) = avail {
                let granted = data.get("total_granted").and_then(|x| x.as_f64()).unwrap_or(0.0);
                let unlimited = data.get("unlimited_quota").and_then(|x| x.as_bool()).unwrap_or(false);
                // New-API 额度单位为 quota，500000 quota = 1 USD；若数值很小则视为已是美元
                let to_usd = |q: f64| if q > 1000.0 { q / 500_000.0 } else { q };
                let usd = to_usd(avail);
                let used_usd = to_usd((granted - avail).max(0.0));
                let label = data.get("name").and_then(|x| x.as_str()).unwrap_or("中转站");
                let note = if unlimited {
                    format!("{label} · 不限额度 · 剩余 ${usd:.2}")
                } else {
                    format!("{label} · 剩余 ${usd:.2} / 已用 ${used_usd:.2}")
                };
                let mut row = stats_row(
                    vec![item("中转站余额", &format!("${usd:.2}"))],
                    &note,
                    "中转站",
                );
                row["credits"] = CreditQuota {
                    unit: "USD".into(),
                    label: "中转站余额".into(),
                    used: used_usd,
                    limit: if granted > 0.0 { Some(to_usd(granted)) } else { None },
                    remaining: Some(usd),
                    ..Default::default()
                }
                .to_json();
                return Ok(row);
            }
        }
    }
    // 2) One-API / 旧版 OpenAI 兼容账单接口
    let sub = http_get(&format!("{base}/v1/dashboard/billing/subscription"), Some(key), None, &[])?;
    let hard = f64_at(&sub, "/hard_limit_usd")
        .or_else(|| f64_at(&sub, "/data/hard_limit_usd"))
        .ok_or_else(|| "中转站账单接口缺 hard_limit_usd".to_string())?;
    let now_s = crate::engine::clock::unix_ms() / 1000;
    let start = now_s - 30 * 86_400;
    let usage = http_get(
        &format!("{base}/v1/dashboard/billing/usage?start_date={start}&end_date={now_s}"),
        Some(key),
        None,
        &[],
    )
    .ok();
    let used = usage
        .as_ref()
        .and_then(|u| f64_at(u, "/total_usage").or_else(|| f64_at(u, "/data/total_usage")))
        .map(|c| c / 100.0)
        .unwrap_or(0.0);
    let remaining = (hard - used).max(0.0);
    let pct = if hard > 0.0 {
        Some(((remaining / hard) * 100.0).clamp(0.0, 100.0).round() as i64)
    } else {
        None
    };
    let note = format!("中转站 · 剩余 ${remaining:.2} / 总额 ${hard:.2}");
    let mut row = if let Some(p) = pct.filter(|_| hard > 0.0) {
        percent_row(p, String::new(), &note, "中转站")
    } else {
        stats_row(vec![item("中转站余额", &format!("${remaining:.2}"))], &note, "中转站")
    };
    row["credits"] = CreditQuota {
        unit: "USD".into(),
        label: "中转站余额".into(),
        used,
        limit: Some(hard),
        remaining: Some(remaining),
        ..Default::default()
    }
    .to_json();
    Ok(row)
}

pub fn key_row(provider: &str, key: &str) -> Option<Value> {
    let cache_key = format!("key:{provider}");
    if let Some(cached) = accounts::cache_get(&cache_key) {
        return Some(cached);
    }
    let fetched: Result<Value, String> = match provider {
        "relay" => match accounts::relay_base() {
            Some(base) => relay_row(&base, key),
            None => Err("未配置中转站地址".to_string()),
        },
        "openrouter" => http_get("https://openrouter.ai/api/v1/credits", Some(key), None, &[])
            .and_then(|v| openrouter_row(&v).ok_or_else(|| "OpenRouter 余额字段解析失败".to_string())),
        "deepseek" => http_get("https://api.deepseek.com/user/balance", Some(key), None, &[])
            .and_then(|v| deepseek_row(&v).ok_or_else(|| "DeepSeek 余额字段解析失败".to_string())),
        "siliconflow" => http_get("https://api.siliconflow.cn/v1/user/info", Some(key), None, &[])
            .and_then(|v| siliconflow_row(&v).ok_or_else(|| "SiliconFlow 余额字段解析失败".to_string())),
        "moonshot" => http_get("https://api.moonshot.cn/v1/users/me/balance", Some(key), None, &[])
            .and_then(|v| moonshot_row(&v).ok_or_else(|| "Moonshot 余额字段解析失败".to_string())),
        "zhipu" => http_get(
            "https://open.bigmodel.cn/api/paas/v4/account/balance",
            Some(key),
            None,
            &[],
        )
        .and_then(|v| zhipu_row(&v).ok_or_else(|| "智谱余额字段解析失败".to_string())),
        "minimax" => http_get(
            "https://api.minimax.chat/v1/user/balance",
            Some(key),
            None,
            &[],
        )
        .and_then(|v| minimax_row(&v).ok_or_else(|| "MiniMax 余额字段解析失败".to_string())),
        _ => Err(format!("不支持的 Key 提供商：{provider}")),
    };
    match fetched {
        Ok(r) => {
            clear_remote_error(&cache_key);
            accounts::cache_put(&cache_key, r.clone());
            Some(r)
        }
        Err(e) => {
            record_remote_error(&cache_key, &e);
            None
        }
    }
}

/// 设置页「测试连接」：直接向官方余额接口发起一次实时请求（不走缓存），回显具体余额或报错。
pub fn test_key(provider: &str, draft_key: Option<&str>) -> Value {
    let key = draft_key
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| accounts::key(provider));
    let Some(key) = key else {
        return serde_json::json!({ "ok": false, "kind": "not_configured", "message": "未填写 API Key" });
    };
    let res: Result<Value, String> = match provider {
        "relay" => match accounts::relay_base() {
            Some(base) => relay_row(&base, &key),
            None => Err("未配置中转站地址".to_string()),
        },
        "openrouter" => http_get("https://openrouter.ai/api/v1/credits", Some(&key), None, &[])
            .and_then(|v| openrouter_row(&v).ok_or_else(|| "字段解析失败".to_string())),
        "deepseek" => http_get("https://api.deepseek.com/user/balance", Some(&key), None, &[])
            .and_then(|v| deepseek_row(&v).ok_or_else(|| "字段解析失败".to_string())),
        "siliconflow" => http_get("https://api.siliconflow.cn/v1/user/info", Some(&key), None, &[])
            .and_then(|v| siliconflow_row(&v).ok_or_else(|| "字段解析失败".to_string())),
        "moonshot" => http_get("https://api.moonshot.cn/v1/users/me/balance", Some(&key), None, &[])
            .and_then(|v| moonshot_row(&v).ok_or_else(|| "字段解析失败".to_string())),
        "zhipu" => http_get(
            "https://open.bigmodel.cn/api/paas/v4/account/balance",
            Some(&key),
            None,
            &[],
        )
        .and_then(|v| zhipu_row(&v).ok_or_else(|| "字段解析失败".to_string())),
        "minimax" => http_get("https://api.minimax.chat/v1/user/balance", Some(&key), None, &[])
            .and_then(|v| minimax_row(&v).ok_or_else(|| "字段解析失败".to_string())),
        _ => Err(format!("不支持的 Key 提供商：{provider}")),
    };
    match res {
        Ok(row) => {
            accounts::cache_put(&format!("key:{provider}"), row.clone());
            serde_json::json!({ "ok": true, "detail": row["note"], "row": row })
        }
        Err(e) => {
            let kind = classify_error(&e);
            serde_json::json!({ "ok": false, "kind": kind, "hint": error_hint(kind), "message": e })
        }
    }
}

pub fn key_sub_balance(provider: &str, key: &str) -> Option<SubBalance> {
    let row = key_row(provider, key)?;
    let label = match provider {
        "openrouter" => "OpenRouter",
        "deepseek" => "DeepSeek",
        "siliconflow" => "SiliconFlow",
        "moonshot" => "Moonshot",
        "zhipu" => "智谱 GLM",
        "minimax" => "MiniMax",
        _ => provider,
    }
    .to_string();
    let pct = if row["kind"] == "percent" {
        row["pct"].as_i64()
    } else {
        None
    };
    let value = row
        .pointer("/items/0/value")
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
        .or_else(|| {
            row.pointer("/credits/remaining")
                .and_then(|x| x.as_f64())
                .map(|r| format!("${r:.2}"))
        })
        .unwrap_or_else(|| row["note"].as_str().unwrap_or("").to_string());
    let detail = row["note"].as_str().unwrap_or("").to_string();
    Some(SubBalance {
        provider: provider.to_string(),
        label,
        value,
        pct,
        detail,
    })
}

#[cfg(test)]
pub fn openrouter_row_for_test(v: &Value) -> Option<Value> {
    openrouter_row(v)
}

#[cfg(test)]
pub fn deepseek_row_for_test(v: &Value) -> Option<Value> {
    deepseek_row(v)
}

#[cfg(test)]
pub fn siliconflow_row_for_test(v: &Value) -> Option<Value> {
    siliconflow_row(v)
}
