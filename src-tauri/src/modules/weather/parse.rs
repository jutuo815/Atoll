use serde_json::{json, Value};
use std::collections::BTreeMap;
pub(crate) fn describe(code: u32) -> (&'static str, &'static str) {
    match code {
        0 => ("sun", "晴"),
        1 => ("partly", "少云"),
        2 => ("partly", "多云"),
        3 => ("overcast", "阴"),
        45 | 48 => ("fog", "雾"),
        51 | 53 | 55 => ("rain1", "毛毛雨"),
        56 | 57 => ("ice", "冻毛雨"),
        61 => ("rain1", "小雨"),
        63 => ("rain2", "中雨"),
        65 => ("rain3", "大雨"),
        66 | 67 => ("ice", "冻雨"),
        71 | 73 | 75 => ("snow", "雪"),
        77 => ("snow", "米雪"),
        80 => ("rain1", "阵雨"),
        81 => ("rain2", "阵雨"),
        82 => ("rain3", "强阵雨"),
        85 | 86 => ("snow", "阵雪"),
        95 => ("thunder", "雷阵雨"),
        96 | 99 => ("thunder", "雷暴冰雹"),
        _ => ("cloud", "未知"),
    }
}

/// 和风天气图标代码 → 本项目的图标码。
/// 代码表：100 晴 / 101-103 多云类 / 104 阴 / 150-154 夜 / 3xx 雨 / 4xx 雪 / 5xx 雾霾沙尘。
pub(crate) fn map_qw_icon(icon: &str, text: &str) -> &'static str {
    let code = icon.trim();
    let mapped = match code {
        "100" | "150" => "sun",
        "101" | "102" | "103" | "151" | "152" | "153" => "partly",
        "104" | "154" => "overcast",
        // 雷阵雨 / 雷阵雨伴冰雹
        "302" | "303" | "304" => "thunder",
        // 阵雨
        "300" | "350" => "rain1",
        "301" | "351" => "rain3",
        // 小雨 / 毛毛雨 / 雨
        "305" | "309" | "399" => "rain1",
        "306" | "315" => "rain2",
        "307" | "316" => "rain3",
        // 大雨 / 暴雨 / 极端降雨
        "308" | "310" | "311" | "312" | "317" | "318" | "319" => "rain4",
        // 冻雨
        "313" => "ice",
        // 雪
        "400" | "401" | "402" | "403" | "407" | "408" | "409" | "410" | "456" | "457" | "499" => "snow",
        "404" | "405" | "406" => "snow",
        // 雾 / 霾 / 沙尘
        "500" | "501" | "502" | "503" | "504" | "507" | "508" | "509" | "510" | "511" | "512" | "513" | "514" | "515" => "fog",
        _ => "",
    };
    if !mapped.is_empty() {
        return mapped;
    }
    // 代码认不出时按文字兜底（宁可近似，不要空白）
    if text.contains("雷") {
        "thunder"
    } else if text.contains("雪") {
        "snow"
    } else if text.contains("冻") {
        "ice"
    } else if text.contains("雾") || text.contains("霾") || text.contains("沙") || text.contains("尘") {
        "fog"
    } else if text.contains("暴雨") || text.contains("大雨") {
        "rain4"
    } else if text.contains("中雨") {
        "rain2"
    } else if text.contains("雨") {
        "rain1"
    } else if text.contains("阴") {
        "overcast"
    } else if text.contains("云") {
        "partly"
    } else if text.contains("晴") {
        "sun"
    } else {
        "cloud"
    }
}

/// 小时雨量分档：1 小 / 2 中 / 3 大 / 4 暴
pub(crate) fn rain_level(mm: f64) -> u8 {
    if mm < 2.5 {
        1
    } else if mm < 8.0 {
        2
    } else if mm < 16.0 {
        3
    } else {
        4
    }
}

pub(crate) fn level_text(l: u8) -> &'static str {
    match l {
        1 => "小雨",
        2 => "中雨",
        3 => "大雨",
        _ => "暴雨",
    }
}

pub(crate) fn level_text_snow(l: u8) -> &'static str {
    match l {
        1 => "小雪",
        2 => "中雪",
        3 => "大雪",
        _ => "暴雪",
    }
}

/// 这一小时下的是雪还是雨：天气码是雪码，或者气温到 0℃ 上下就算雪
pub(crate) fn is_snow(code: f64, temp: f64) -> bool {
    matches!(code as u32, 71 | 73 | 75 | 77 | 85 | 86) || temp <= 0.5
}

/// Open-Meteo 预报地址。风速必须显式 `wind_speed_unit=ms`：
/// 默认单位是 km/h，拿 km/h 的数去比 m/s 的 6 级风门槛（10.8 m/s）会天天误报大风。
pub(crate) fn forecast_url(lat: f64, lon: f64) -> String {
    format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}\
         &current=temperature_2m,apparent_temperature,weather_code,wind_speed_10m\
         &hourly=precipitation,precipitation_probability,weather_code,temperature_2m\
         &daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max,precipitation_sum\
         &wind_speed_unit=ms&forecast_days=7&timezone=auto"
    )
}

/// 长条/徽章上用的天气码：降水达到中档（level ≥ 2）时跟着降水走；
/// 下的是雪就返回 snow，不能把雪画成雨滴。
pub(crate) fn hourly_code(base: &str, rain: &Option<Value>) -> String {
    if let Some(r) = rain {
        let level = r.get("level").and_then(|x| x.as_u64()).unwrap_or(1);
        if level >= 2 {
            let snow = r.get("snow").and_then(|x| x.as_bool()).unwrap_or(false);
            return if snow {
                "snow".to_string()
            } else {
                format!("rain{level}")
            };
        }
    }
    base.to_string()
}

pub(crate) fn arr(v: &Value, key: &str) -> Vec<f64> {
    v.get(key)
        .and_then(|x| x.as_array())
        .map(|a| {
            a.iter()
                .map(|x| {
                    x.as_f64()
                        .or_else(|| x.as_i64().map(|i| i as f64))
                        .or_else(|| {
                            // 天气码是数字，但有的字段是 null
                            x.as_u64().map(|u| u as f64)
                        })
                        .unwrap_or(0.0)
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn times(v: &Value) -> Vec<String> {
    v.get("hourly")
        .and_then(|h| h.get("time"))
        .and_then(|t| t.as_array())
        .map(|a| {
            a.iter()
                .map(|x| x.as_str().unwrap_or("").to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// 预报里的第 i 个小时是不是在下雨（雨量≥0.1mm 或概率≥55%）
pub(crate) fn is_wet(mm: f64, prob: f64, code: f64) -> bool {
    mm >= 0.1 || (prob >= 55.0 && code >= 51.0)
}

/// daily.time（"2026-12-22" 这种字符串）——`arr` 只管数字，日期得单独取
pub(crate) fn daily_dates(daily: &Value) -> Vec<String> {
    daily
        .get("time")
        .and_then(|t| t.as_array())
        .map(|a| {
            a.iter()
                .map(|x| x.as_str().unwrap_or("").to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// "2026-12-22" → "周二"。算不出来就空串，不编。
pub(crate) fn weekday_cn(date: &str) -> String {
    let mut it = date.split('-');
    let (Some(y), Some(m), Some(d)) = (it.next(), it.next(), it.next()) else {
        return String::new();
    };
    let (Ok(y), Ok(m), Ok(d)) = (y.parse::<i64>(), m.parse::<i64>(), d.parse::<i64>()) else {
        return String::new();
    };
    // 1970-01-01 是周四：epoch_day % 7 == 0 对应周四，周一为 0 就是 +3
    let mon0 = ((crate::engine::clock::days_from_civil(y, m, d) + 3).rem_euclid(7)) as usize;
    ["周一", "周二", "周三", "周四", "周五", "周六", "周日"][mon0].to_string()
}

/// 预警（推算）：返回 (级别, 名称, 原因)
pub(crate) fn warnings(
    t_now: f64,
    t_min12: f64,
    wind: f64,
    peak_mm: f64,
) -> Vec<(String, &'static str, String)> {
    let mut out: Vec<(String, &'static str, String)> = Vec::new();

    // 道路结冰：温度到 0℃ 上下又有降水
    if (t_now <= 0.5 || t_min12 <= 0.0) && peak_mm > 0.2 {
        out.push((
            "blue".into(),
            "道路结冰",
            format!("气温 {t_now:.0}°（未来最低 {t_min12:.0}°）且有降水"),
        ));
    }

    // 降雨量级
    if peak_mm >= 2.5 {
        let (lvl, why) = if peak_mm >= 32.0 {
            ("red", "短时强降雨")
        } else if peak_mm >= 16.0 {
            ("orange", "雨很大")
        } else if peak_mm >= 8.0 {
            ("yellow", "雨比较大")
        } else {
            ("blue", "有雨")
        };
        out.push((
            lvl.into(),
            "降雨",
            format!("{why} · 峰值 {peak_mm:.1} mm/h"),
        ));
    }

    // 风（6 级 10.8 m/s 起）
    if wind >= 17.2 {
        out.push(("yellow".into(), "大风", format!("风速 {wind:.1} m/s")));
    } else if wind >= 10.8 {
        out.push(("blue".into(), "大风", format!("风速 {wind:.1} m/s")));
    }

    // 高温
    if t_now >= 37.0 {
        out.push(("orange".into(), "高温", format!("气温 {t_now:.0}°")));
    } else if t_now >= 35.0 {
        out.push(("yellow".into(), "高温", format!("气温 {t_now:.0}°")));
    }
    out
}

pub(crate) fn now_triggers_minutely(now_raw: Option<&Value>) -> bool {
    let Some(v) = now_raw else { return false };
    let now = v.get("now").unwrap_or(v);
    let text = vstr(now, "text");
    let icon = vstr(now, "icon");
    if ["雨", "雪", "雷", "阴", "雾", "霾"]
        .iter()
        .any(|w| text.contains(w))
    {
        return true;
    }
    let mapped = map_qw_icon(&icon, &text);
    if matches!(
        mapped,
        "rain1" | "rain2" | "rain3" | "rain4" | "snow" | "thunder" | "overcast" | "fog" | "ice"
    ) {
        return true;
    }
    let ic = icon.trim();
    ic.starts_with('3')
        || ic.starts_with('4')
        || ic.starts_with('5')
        || matches!(ic, "104" | "154" | "302" | "303" | "304")
}

pub(crate) fn pop_first6_24h(hourly_raw: Option<&Value>) -> f64 {
    hourly_raw
        .and_then(|v| v.get("hourly"))
        .and_then(|h| h.as_array())
        .map(|a| {
            a.iter()
                .take(6)
                .filter_map(|h| vf(h, "pop"))
                .fold(0.0_f64, f64::max)
        })
        .unwrap_or(0.0)
}

pub(crate) fn minutely_worth(data: &BTreeMap<String, Value>) -> bool {
    now_triggers_minutely(data.get("now")) || pop_first6_24h(data.get("hourly")) >= 20.0
}
pub(crate) fn vf(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(|x| {
        x.as_f64()
            .or_else(|| x.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
    })
}

pub(crate) fn vstr(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

pub(crate) fn clip_chars(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        s.to_string()
    } else {
        let head: String = s.chars().take(max.saturating_sub(1)).collect();
        format!("{head}…")
    }
}

/// 和风预警级别 → 前端配色档（blue / yellow / orange / red）
pub(crate) fn qw_warn_level(color: &str, level: &str, text: &str) -> &'static str {
    let probe = format!("{color} {level}").to_lowercase();
    if probe.contains("red") || probe.contains("红") {
        "red"
    } else if probe.contains("orange") || probe.contains("橙") {
        "orange"
    } else if probe.contains("yellow") || probe.contains("黄") {
        "yellow"
    } else {
        let _ = text;
        "blue"
    }
}

pub(crate) fn qw_is_snow(icon: &str, temp: f64) -> bool {
    icon.trim().starts_with('4') || temp <= 0.5
}

pub(crate) fn url_escape(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

pub(crate) fn parse_aqi_v7(v: &Value) -> Option<Value> {
    let now = v.get("now")?;
    let aqi = vf(now, "aqi")?;
    Some(json!({
        "aqi": aqi.round() as i64,
        "category": vstr(now, "category"),
        "level": vstr(now, "level"),
    }))
}

pub(crate) fn parse_aqi_v1(v: &Value) -> Option<Value> {
    let idx = v.get("indexes").and_then(|x| x.as_array())?;
    let pick = idx
        .iter()
        .find(|x| vstr(x, "code") == "cn-mee")
        .or_else(|| idx.iter().find(|x| vstr(x, "name").contains("中国")))
        .or_else(|| idx.first())?;
    let aqi = vf(pick, "aqi").or_else(|| vstr(pick, "aqiDisplay").parse::<f64>().ok())?;
    Some(json!({
        "aqi": aqi.round() as i64,
        "category": vstr(pick, "category"),
        "level": vstr(pick, "level"),
    }))
}
pub(crate) fn parse_nowcast(v: &Value, desc: &str, temp: f64) -> Option<Value> {
    let arr = v.get("minutely")?.as_array()?;
    if arr.is_empty() {
        return None;
    }
    let mut pts: Vec<(f64, bool)> = Vec::with_capacity(arr.len());
    for it in arr {
        let p = vf(it, "precip").unwrap_or(0.0);
        let typ = vstr(it, "type").to_lowercase();
        let snow = typ.contains("snow") || typ.contains("雪") || (typ.is_empty() && temp <= 0.5);
        pts.push((p, snow));
    }
    let thr = 0.02;
    let first_wet = pts.iter().position(|&(p, _)| p >= thr);
    let mut text = String::new();
    let mut start_min: i64 = -1;
    let mut kind = "rain";
    if let Some(i) = first_wet {
        let snow = pts[i].1 || desc.contains('雪') || temp <= 0.5;
        kind = if snow { "snow" } else { "rain" };
        let word = if snow { "下雪" } else { "下雨" };
        start_min = i as i64 * 5;
        if i == 0 {
            // 正在下：看什么时候停
            let stop = pts.iter().skip(1).position(|&(p, _)| p < thr).map(|j| (j + 1) as i64 * 5);
            text = match stop {
                Some(m) => format!("正在{word}，约 {m} 分钟后停"),
                None => format!("正在{word}，未来两小时持续"),
            };
        } else {
            text = format!("{start_min} 分钟后开始{word}");
        }
    }
    let summary = vstr(v, "summary");
    Some(json!({
        "text": text,
        "summary": summary,
        "start_min": start_min,
        "kind": kind,
        "points": pts.iter().map(|(p, _)| (*p * 100.0).round() / 100.0).collect::<Vec<_>>(),
    }))
}
