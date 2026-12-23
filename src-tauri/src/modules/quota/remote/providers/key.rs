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

pub fn key_row(provider: &str, key: &str) -> Option<Value> {
    let cache_key = format!("key:{provider}");
    if let Some(cached) = accounts::cache_get(&cache_key) {
        return Some(cached);
    }
    let row = match provider {
        "openrouter" => http_get("https://openrouter.ai/api/v1/credits", Some(key), None, &[])
            .ok()
            .and_then(|v| openrouter_row(&v)),
        "deepseek" => http_get("https://api.deepseek.com/user/balance", Some(key), None, &[])
            .ok()
            .and_then(|v| deepseek_row(&v)),
        "siliconflow" => http_get("https://api.siliconflow.cn/v1/user/info", Some(key), None, &[])
            .ok()
            .and_then(|v| siliconflow_row(&v)),
        "moonshot" => http_get("https://api.moonshot.cn/v1/users/me/balance", Some(key), None, &[])
            .ok()
            .and_then(|v| moonshot_row(&v)),
        "zhipu" => http_get(
            "https://open.bigmodel.cn/api/paas/v4/account/balance",
            Some(key),
            None,
            &[],
        )
        .ok()
        .and_then(|v| zhipu_row(&v)),
        "minimax" => http_get(
            "https://api.minimax.chat/v1/user/balance",
            Some(key),
            None,
            &[],
        )
        .ok()
        .and_then(|v| minimax_row(&v)),
        _ => None,
    };
    if let Some(ref r) = row {
        accounts::cache_put(&cache_key, r.clone());
    }
    row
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
