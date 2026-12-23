use serde_json::{json, Value};
use std::time::Duration;
use super::parse::*;
// ───────────────────────────── Open-Meteo 兜底 ─────────────────────────────

pub(crate) fn fetch_open_meteo(lat: f64, lon: f64, place: &str) -> Result<Value, String> {
    let url = forecast_url(lat, lon);

    let body = ureq::AgentBuilder::new()
        .timeout(Duration::from_millis(6000))
        .build()
        .get(&url)
        .call()
        .map_err(|e| format!("请求失败：{e}"))?
        .into_string()
        .map_err(|e| format!("读取响应失败：{e}"))?;

    let v: Value = serde_json::from_str(&body).map_err(|e| format!("响应不是 JSON：{e}"))?;
    let cur = v
        .get("current")
        .ok_or_else(|| "响应里没有 current 字段".to_string())?;

    let temp = cur
        .get("temperature_2m")
        .and_then(|x| x.as_f64())
        .ok_or_else(|| "没有温度".to_string())?;
    let feels = cur
        .get("apparent_temperature")
        .and_then(|x| x.as_f64())
        .unwrap_or(temp);
    let code = cur
        .get("weather_code")
        .and_then(|x| x.as_u64())
        .unwrap_or(3) as u32;
    let wind = cur
        .get("wind_speed_10m")
        .and_then(|x| x.as_f64())
        .unwrap_or(0.0);
    let (icon, desc) = describe(code);

    // ── 逐小时：从"现在这个小时"开始看未来 24 小时 ─────────────────
    let ht = times(&v);
    let hmm = v
        .get("hourly")
        .map(|h| arr(h, "precipitation"))
        .unwrap_or_default();
    let hprob = v
        .get("hourly")
        .map(|h| arr(h, "precipitation_probability"))
        .unwrap_or_default();
    let hcode = v
        .get("hourly")
        .map(|h| arr(h, "weather_code"))
        .unwrap_or_default();
    let htemp = v
        .get("hourly")
        .map(|h| arr(h, "temperature_2m"))
        .unwrap_or_default();

    let now_key = cur
        .get("time")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    // API 的 time 是 "2026-12-22T00:00"，逐小时也是同样格式：对到当前小时
    let start = ht
        .iter()
        .position(|t| t.as_str() <= now_key.as_str() && !t.is_empty())
        .map(|i| {
            // 找到最后一个 ≤ now 的小时
            let mut k = i;
            while k + 1 < ht.len() && ht[k + 1].as_str() <= now_key.as_str() {
                k += 1;
            }
            k
        })
        .unwrap_or(0);

    let hour_at = |i: usize| -> (f64, f64, f64, f64) {
        (
            *hmm.get(i).unwrap_or(&0.0),
            *hprob.get(i).unwrap_or(&0.0),
            *hcode.get(i).unwrap_or(&0.0),
            *htemp.get(i).unwrap_or(&temp),
        )
    };

    // 多久之后开始下、下多大、下多久
    let mut rain: Option<Value> = None;
    let mut wet: Option<usize> = None;
    for k in 0..24 {
        let (mm, prob, c, _) = hour_at(start + k);
        if is_wet(mm, prob, c) {
            wet = Some(k);
            break;
        }
    }
    let mut peak_mm = 0.0_f64;
    for k in 0..12 {
        peak_mm = peak_mm.max(hour_at(start + k).0);
    }
    let t_min12 = (0..12)
        .map(|k| hour_at(start + k).3)
        .fold(f64::INFINITY, f64::min);

    if let Some(k0) = wet {
        let (mm0, prob0, c0, _) = hour_at(start + k0);
        // 持续到第一个不下的小时
        let mut len = 1;
        let mut peak = mm0;
        for k in (k0 + 1)..24 {
            let (mm, prob, c, _) = hour_at(start + k);
            if !is_wet(mm, prob, c) {
                break;
            }
            peak = peak.max(mm);
            len += 1;
        }
        let lvl = rain_level(peak.max(mm0));
        let snow = is_snow(c0, hour_at(start + k0).3);
        rain = Some(json!({
            "start_h": k0,
            "len_h": len,
            "mm": mm0,
            "peak_mm": peak,
            "prob": prob0,
            "level": lvl,
            "snow": snow,
            "level_text": if snow { level_text_snow(lvl) } else { level_text(lvl) },
            "code": describe(c0 as u32).0,
        }));
    }

    // 未来 6 小时的条：图标 / 温度 / 降水概率
    let hours: Vec<Value> = (0..6)
        .map(|k| {
            let (mm, prob, c, t) = hour_at(start + k);
            let hh = ht
                .get(start + k)
                .and_then(|s| s.get(11..13).map(|x| x.to_string()))
                .unwrap_or_else(|| "--".into());
            let lvl = rain_level(mm);
            let icon = if is_wet(mm, prob, c) {
                if is_snow(c, t) {
                    "snow".to_string()
                } else {
                    format!("rain{}", lvl)
                }
            } else {
                describe(c as u32).0.to_string()
            };
            json!({ "t": hh, "icon": icon, "temp": t.round() as i64, "prob": prob.round() as i64 })
        })
        .collect();

    let warn = warnings(temp, t_min12, wind, peak_mm);
    let warn_json: Vec<Value> = warn
        .iter()
        .map(|(lvl, name, why)| json!({ "level": lvl, "name": name, "why": why }))
        .collect();

    let hourly_icon = hourly_code(icon, &rain);

    // 今日最高/最低
    let daily_max = v
        .get("daily")
        .map(|d| arr(d, "temperature_2m_max"))
        .and_then(|a| a.first().copied());
    let daily_min = v
        .get("daily")
        .map(|d| arr(d, "temperature_2m_min"))
        .and_then(|a| a.first().copied());

    // ── 未来 7 天 ────────────────────────────────────────────────
    // 只输出读得到的格子：某天缺最高温就整个格子不给，不拿 "--" 充数。
    let mut days: Vec<Value> = Vec::new();
    if let Some(d) = v.get("daily") {
        let dts = daily_dates(d);
        let dmax = arr(d, "temperature_2m_max").to_vec();
        let dmin = arr(d, "temperature_2m_min").to_vec();
        let dcode = arr(d, "weather_code").to_vec();
        let dprob = arr(d, "precipitation_probability_max").to_vec();
        let dsum = arr(d, "precipitation_sum").to_vec();
        for (i, date) in dts.iter().enumerate() {
            let (Some(hi), Some(lo)) = (dmax.get(i).copied(), dmin.get(i).copied()) else {
                continue;
            };
            let c = dcode.get(i).copied().unwrap_or(3.0) as u32;
            let prob = dprob.get(i).copied().unwrap_or(0.0);
            let sum = dsum.get(i).copied().unwrap_or(0.0);
            // 全天有降水（≥0.2mm）就按量给档，图标里的雨滴数仍然=量级
            let icon = if is_wet(sum, prob, c as f64) || sum >= 0.2 {
                if is_snow(c as f64, lo) {
                    "snow".to_string()
                } else {
                    format!("rain{}", rain_level(sum / 6.0)) // 日累计→大致的小时强度
                }
            } else {
                describe(c).0.to_string()
            };
            days.push(json!({
                "date": date,
                "wd": weekday_cn(date),
                "today": i == 0,
                "icon": icon,
                "tmax": hi.round() as i64,
                "tmin": lo.round() as i64,
                "prob": prob.round() as i64,
                "mm": (sum * 10.0).round() / 10.0,
            }));
        }
    }

    Ok(json!({
        "provider": "open-meteo",
        "code": hourly_icon,
        "wmo": code,
        "desc": desc,
        "temp_c": temp.round() as i64,
        "feels_c": feels.round() as i64,
        "wind": (wind * 10.0).round() / 10.0,
        "tmax": daily_max.map(|x| x.round() as i64),
        "tmin": daily_min.map(|x| x.round() as i64),
        "place": place,
        "rain": rain,
        "nowcast": Value::Null,
        "hours": hours,
        "days": days,
        "warn": warn_json,
        "aqi": Value::Null,
        "alert_kind": "推算",
        "source": "Open-Meteo（预警按气温/降水/风速推算，无分钟级降水）",
    }))
}
