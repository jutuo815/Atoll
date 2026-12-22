// 天气：和风天气（Ed25519 JWT 官方数据）为主，Open-Meteo 兜底
//
// 取三类数据拼成"够用的天气页"：
//   current  —— 现在：温度、体感、天气码、风速
//   hourly   —— 未来 24 小时：降水、降水概率、天气码、温度（用来算"几小时后下雨、下多大"）
//   daily    —— 今天：最高/最低温
//
// 雨的强度按国标小时雨量分档（mm/h）：<2.5 小、<8 中、<16 大、≥16 暴雨。
// 图标上"云下面几滴"就是这一档的数字（1~4 滴）。
//
// 和风天气（QWeather v7）：
//   · 鉴权：EdDSA（Ed25519）JWT —— header {"alg":"EdDSA","kid":kid}，
//     payload {"sub":项目ID,"iat":iat,"exp":exp}；每次请求带 Authorization: Bearer <token>。
//   · 私钥只留在 %APPDATA%\atoll\qweather-ed25519-private.pem，后端读取签发；
//     绝不塞进 config.json、也绝不发给前端。用纯 Rust ed25519-dalek 从 PKCS#8 PEM 解析，
//     不经过 Windows 证书库 / CNG / Windows Hello（不会触发"安全中心需要加密密钥"弹窗）。
//   · 接口：/v7/weather/now、/v7/weather/24h、/v7/weather/7d、/v7/warning/now（官方预警）、
//     /v7/air/now（空气质量，失败再试 /airquality/v1/current/{lat}/{lon}）、/geo/v2/city/lookup。
//   · 缺凭据 / 网络失败 / 套餐不含该接口 → 自动回退 Open-Meteo（预警改标"推算"），不编造官方预警。
//
// 失败（断网、超时）返回 Err：框架保留上一次成功的数据，图标停在上一状态，不会变灰。

use base64::Engine as _;
use ed25519_dalek::pkcs8::DecodePrivateKey;
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::engine::config::{QWeatherCfg, WxCfg};
use crate::engine::module::{Cost, Module};

pub type CfgHandle = Arc<Mutex<crate::engine::config::Config>>;

pub struct Weather {
    cfg: CfgHandle,
    calls: AtomicU32,
}

enum Fault {
    None,
    AfterFirst,
    Always,
}

fn fault() -> Fault {
    match std::env::var("ATOLL_FAULT").ok().as_deref() {
        Some("weather") => Fault::AfterFirst,
        Some("weather-hard") => Fault::Always,
        _ => Fault::None,
    }
}

/// WMO 天气码 → (图标码, 中文描述)；雨的档位由降水量另算
/// 图标码：sun / partly / cloud / overcast / rain1..4 / snow / thunder / fog / ice（frontend I.wx 同名）
fn describe(code: u32) -> (&'static str, &'static str) {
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
fn map_qw_icon(icon: &str, text: &str) -> &'static str {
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
fn rain_level(mm: f64) -> u8 {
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

fn level_text(l: u8) -> &'static str {
    match l {
        1 => "小雨",
        2 => "中雨",
        3 => "大雨",
        _ => "暴雨",
    }
}

fn level_text_snow(l: u8) -> &'static str {
    match l {
        1 => "小雪",
        2 => "中雪",
        3 => "大雪",
        _ => "暴雪",
    }
}

/// 这一小时下的是雪还是雨：天气码是雪码，或者气温到 0℃ 上下就算雪
fn is_snow(code: f64, temp: f64) -> bool {
    matches!(code as u32, 71 | 73 | 75 | 77 | 85 | 86) || temp <= 0.5
}

/// Open-Meteo 预报地址。风速必须显式 `wind_speed_unit=ms`：
/// 默认单位是 km/h，拿 km/h 的数去比 m/s 的 6 级风门槛（10.8 m/s）会天天误报大风。
fn forecast_url(lat: f64, lon: f64) -> String {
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
fn hourly_code(base: &str, rain: &Option<Value>) -> String {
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

fn arr(v: &Value, key: &str) -> Vec<f64> {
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

fn times(v: &Value) -> Vec<String> {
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
fn is_wet(mm: f64, prob: f64, code: f64) -> bool {
    mm >= 0.1 || (prob >= 55.0 && code >= 51.0)
}

/// daily.time（"2026-12-22" 这种字符串）——`arr` 只管数字，日期得单独取
fn daily_dates(daily: &Value) -> Vec<String> {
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
fn weekday_cn(date: &str) -> String {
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
fn warnings(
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

// ───────────────────────────── 和风天气 ─────────────────────────────

fn epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn b64url(data: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(data)
}

/// 用一把已解析的 Ed25519 私钥签和风天气要求的 JWT（EdDSA）
fn sign_jwt(key: &SigningKey, kid: &str, sub: &str, now: u64) -> String {
    let header = json!({ "alg": "EdDSA", "kid": kid.trim() }).to_string();
    let payload = json!({
        "sub": sub.trim(),
        "iat": now.saturating_sub(30),
        "exp": now + 900,
    })
    .to_string();
    let signing_input = format!("{}.{}", b64url(header.as_bytes()), b64url(payload.as_bytes()));
    let sig = key.sign(signing_input.as_bytes());
    format!("{signing_input}.{}", b64url(&sig.to_bytes()))
}

/// 解 PKCS#8 PEM（`-----BEGIN PRIVATE KEY-----` 的 Ed25519 私钥）→ DER → SigningKey。
/// 自己剥 PEM 头尾再 base64 解码，不依赖 pkcs8 的 pem feature。
fn parse_private_pem(pem: &str) -> Result<SigningKey, String> {
    let body: String = pem
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.starts_with("-----") && !l.is_empty())
        .collect();
    let der = base64::engine::general_purpose::STANDARD
        .decode(body.as_bytes())
        .map_err(|e| format!("私钥不是合法 PEM（base64 解不开）：{e}"))?;
    SigningKey::from_pkcs8_der(&der)
        .map_err(|e| format!("私钥解析失败（需要 Ed25519 PKCS#8 PEM）：{e}"))
}

fn sign_jwt_with_pem(pem: &str, kid: &str, sub: &str, now: u64) -> Result<String, String> {
    let key = parse_private_pem(pem)?;
    Ok(sign_jwt(&key, kid, sub, now))
}

type TokenCache = Option<(String, u64, String, String)>; // token, refresh_at, kid, sub

fn token_cache() -> &'static Mutex<TokenCache> {
    static CACHE: std::sync::OnceLock<Mutex<TokenCache>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

fn qweather_token(qw: &QWeatherCfg) -> Result<String, String> {
    let now = epoch_secs();
    {
        let cache = token_cache().lock().map_err(|_| "token 锁坏了".to_string())?;
        if let Some((tok, refresh_at, kid, sub)) = cache.as_ref() {
            if now + 30 < *refresh_at && kid == qw.kid.trim() && sub == qw.sub.trim() {
                return Ok(tok.clone());
            }
        }
    }
    let pem_path = crate::engine::paths::qweather_key_file();
    let pem = std::fs::read_to_string(&pem_path).map_err(|e| {
        format!(
            "读不到和风私钥 {}（{e}）：把 Ed25519 私钥放到这个位置，再填好凭据 ID / 项目 ID / API Host",
            pem_path.display()
        )
    })?;
    let token = sign_jwt_with_pem(&pem, &qw.kid, &qw.sub, now)?;
    let mut cache = token_cache().lock().map_err(|_| "token 锁坏了".to_string())?;
    *cache = Some((
        token.clone(),
        now + 720, // 15 分钟有效，提前 ~3 分钟续签
        qw.kid.trim().to_string(),
        qw.sub.trim().to_string(),
    ));
    Ok(token)
}

fn qweather_base(qw: &QWeatherCfg) -> Result<String, String> {
    let raw = qw.host.trim().trim_end_matches('/');
    if raw.is_empty() {
        return Err("未填 API Host（和风控制台 → 项目管理里的专属 API Host）".into());
    }
    let host = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))
        .unwrap_or(raw);
    let host = host.trim_end_matches('/');
    if host.is_empty() {
        return Err("API Host 格式不对".into());
    }
    Ok(format!("https://{host}"))
}

fn http_get_json(url: &str, token: Option<&str>, timeout_ms: u64) -> Result<Value, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_millis(timeout_ms))
        .build();
    let mut req = agent.get(url);
    if let Some(t) = token {
        req = req.set("Authorization", &format!("Bearer {t}"));
    }
    match req.call() {
        Ok(resp) => {
            let body = resp.into_string().map_err(|e| format!("读取响应失败：{e}"))?;
            serde_json::from_str(&body).map_err(|e| format!("响应不是 JSON：{e}"))
        }
        Err(ureq::Error::Status(code, resp)) => {
            let body = resp.into_string().unwrap_or_default();
            let detail = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| {
                    v.pointer("/error/detail")
                        .or_else(|| v.pointer("/error/title"))
                        .and_then(|x| x.as_str().map(|s| s.to_string()))
                })
                .unwrap_or_else(|| body.chars().take(100).collect());
            Err(format!("HTTP {code}：{detail}"))
        }
        Err(e) => Err(format!("请求失败：{e}")),
    }
}

fn qw_check_code(what: &str, v: &Value) -> Result<(), String> {
    if let Some(code) = v.get("code").and_then(|x| x.as_str()) {
        if code != "200" {
            return Err(format!("和风{what}返回 code={code}"));
        }
    }
    Ok(())
}

fn vf(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(|x| {
        x.as_f64()
            .or_else(|| x.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
    })
}

fn vstr(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn clip_chars(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        s.to_string()
    } else {
        let head: String = s.chars().take(max.saturating_sub(1)).collect();
        format!("{head}…")
    }
}

/// 和风预警级别 → 前端配色档（blue / yellow / orange / red）
fn qw_warn_level(color: &str, level: &str, text: &str) -> &'static str {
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

fn qw_is_snow(icon: &str, temp: f64) -> bool {
    icon.trim().starts_with('4') || temp <= 0.5
}

fn url_escape(s: &str) -> String {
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

fn qweather_aqi(base: &str, token: &str, wx: &WxCfg) -> Option<Value> {
    let loc = format!("{:.2},{:.2}", wx.lon, wx.lat);
    // 老套餐常见：/v7/air/now
    if let Ok(v) = http_get_json(
        &format!("{base}/v7/air/now?location={loc}&lang=zh"),
        Some(token),
        5000,
    ) {
        if let Some(now) = v.get("now") {
            if let Some(aqi) = vf(now, "aqi") {
                return Some(json!({
                    "aqi": aqi.round() as i64,
                    "category": vstr(now, "category"),
                    "level": vstr(now, "level"),
                }));
            }
        }
    }
    // 新版 Air Quality API：/airquality/v1/current/{lat}/{lon}
    if let Ok(v) = http_get_json(
        &format!("{base}/airquality/v1/current/{:.4}/{:.4}", wx.lat, wx.lon),
        Some(token),
        5000,
    ) {
        let idx = v.get("indexes").and_then(|x| x.as_array())?;
        let pick = idx
            .iter()
            .find(|x| vstr(x, "code") == "cn-mee")
            .or_else(|| idx.iter().find(|x| vstr(x, "name").contains("中国")))
            .or_else(|| idx.first())?;
        let aqi = vf(pick, "aqi")
            .or_else(|| vstr(pick, "aqiDisplay").parse::<f64>().ok())?;
        return Some(json!({
            "aqi": aqi.round() as i64,
            "category": vstr(pick, "category"),
            "level": vstr(pick, "level"),
        }));
    }
    None
}

fn fetch_qweather(wx: &WxCfg) -> Result<Value, String> {
    let qw = &wx.qweather;
    if !qw.enabled {
        return Err("和风天气未启用".into());
    }
    if qw.kid.trim().is_empty() || qw.sub.trim().is_empty() || qw.host.trim().is_empty() {
        return Err("和风凭据未填完整（凭据 ID / 项目 ID / API Host）".into());
    }
    let base = qweather_base(qw)?;
    let token = qweather_token(qw)?;
    let loc = format!("{:.2},{:.2}", wx.lon, wx.lat);

    // ── 实时 ────────────────────────────────────────────────────────
    let now_v = http_get_json(
        &format!("{base}/v7/weather/now?location={loc}&lang=zh"),
        Some(&token),
        6000,
    )?;
    qw_check_code("实时天气", &now_v)?;
    let now = now_v
        .get("now")
        .ok_or_else(|| "和风实时天气响应里没有 now".to_string())?;
    let temp = vf(now, "temp").ok_or_else(|| "和风实时天气没有温度".to_string())?;
    let feels = vf(now, "feelsLike").unwrap_or(temp);
    let icon_code = vstr(now, "icon");
    let text = vstr(now, "text");
    let base_icon = map_qw_icon(&icon_code, &text);
    let wind_ms = vf(now, "windSpeed").unwrap_or(0.0) / 3.6;

    // ── 逐小时（24h，失败就空着，不让整页挂掉）──────────────────────
    let mut hourly: Vec<Value> = Vec::new();
    if let Ok(hv) = http_get_json(
        &format!("{base}/v7/weather/24h?location={loc}&lang=zh"),
        Some(&token),
        6000,
    ) {
        if qw_check_code("24小时预报", &hv).is_ok() {
            if let Some(a) = hv.get("hourly").and_then(|x| x.as_array()) {
                hourly = a.clone();
            }
        }
    }
    // 和风的 hourly 第一项就是当前小时；每项取 (mm, pop, icon, text, temp, hh)
    struct QwHour {
        mm: f64,
        prob: f64,
        icon: String,
        text: String,
        temp: f64,
        hh: String,
    }
    let qh: Vec<QwHour> = hourly
        .iter()
        .map(|h| {
            let fx = vstr(h, "fxTime");
            let hh = fx
                .get(11..13)
                .map(|s| s.to_string())
                .unwrap_or_else(|| "--".into());
            QwHour {
                mm: vf(h, "precip").unwrap_or(0.0),
                prob: vf(h, "pop").unwrap_or(0.0),
                icon: vstr(h, "icon"),
                text: vstr(h, "text"),
                temp: vf(h, "temp").unwrap_or(temp),
                hh,
            }
        })
        .collect();
    let qh_at = |i: usize| -> Option<&QwHour> { qh.get(i) };
    let qw_wet = |h: &QwHour| -> bool { h.mm >= 0.1 || (h.prob >= 55.0 && h.icon.starts_with('3')) };

    let mut rain: Option<Value> = None;
    let mut peak_mm = 0.0_f64;
    for k in 0..12 {
        if let Some(h) = qh_at(k) {
            peak_mm = peak_mm.max(h.mm);
        }
    }
    if let Some(k0) = (0..24).find(|&k| qh_at(k).map(qw_wet).unwrap_or(false)) {
        let h0 = qh_at(k0).unwrap();
        let mut len = 1;
        let mut peak = h0.mm;
        for k in (k0 + 1)..24 {
            match qh_at(k) {
                Some(h) if qw_wet(h) => {
                    peak = peak.max(h.mm);
                    len += 1;
                }
                _ => break,
            }
        }
        let lvl = rain_level(peak.max(h0.mm).max(0.01));
        let snow = qw_is_snow(&h0.icon, h0.temp);
        rain = Some(json!({
            "start_h": k0,
            "len_h": len,
            "mm": h0.mm,
            "peak_mm": peak,
            "prob": h0.prob,
            "level": lvl,
            "snow": snow,
            "level_text": if snow { level_text_snow(lvl) } else { level_text(lvl) },
            "code": map_qw_icon(&h0.icon, &h0.text),
        }));
    }

    // 未来 6 小时条
    let mut hours: Vec<Value> = Vec::new();
    for k in 0..6 {
        let Some(h) = qh_at(k) else { continue };
        let icon = if qw_wet(h) {
            if qw_is_snow(&h.icon, h.temp) {
                "snow".to_string()
            } else {
                format!("rain{}", rain_level(h.mm.max(0.01)))
            }
        } else {
            map_qw_icon(&h.icon, &h.text).to_string()
        };
        hours.push(json!({
            "t": h.hh,
            "icon": icon,
            "temp": h.temp.round() as i64,
            "prob": h.prob.round() as i64,
        }));
    }

    // ── 7 天 ───────────────────────────────────────────────────────
    let mut days: Vec<Value> = Vec::new();
    let mut tmax: Option<i64> = None;
    let mut tmin: Option<i64> = None;
    if let Ok(dv) = http_get_json(
        &format!("{base}/v7/weather/7d?location={loc}&lang=zh"),
        Some(&token),
        6000,
    ) {
        if qw_check_code("7天预报", &dv).is_ok() {
            if let Some(list) = dv.get("daily").and_then(|x| x.as_array()) {
                for (i, d) in list.iter().enumerate() {
                    let (Some(hi), Some(lo)) = (vf(d, "tempMax"), vf(d, "tempMin")) else {
                        continue;
                    };
                    let date = vstr(d, "fxDate");
                    let ic = vstr(d, "iconDay");
                    let tx = vstr(d, "textDay");
                    let prob = vf(d, "pop").unwrap_or(0.0);
                    let sum = vf(d, "precip").unwrap_or(0.0);
                    let icon = if prob >= 55.0 || sum >= 0.2 {
                        if qw_is_snow(&ic, lo) {
                            "snow".to_string()
                        } else {
                            format!("rain{}", rain_level((sum / 6.0).max(0.01)))
                        }
                    } else {
                        map_qw_icon(&ic, &tx).to_string()
                    };
                    if i == 0 {
                        tmax = Some(hi.round() as i64);
                        tmin = Some(lo.round() as i64);
                    }
                    days.push(json!({
                        "date": date,
                        "wd": weekday_cn(&date),
                        "today": i == 0,
                        "icon": icon,
                        "tmax": hi.round() as i64,
                        "tmin": lo.round() as i64,
                        "prob": prob.round() as i64,
                        "mm": (sum * 10.0).round() / 10.0,
                    }));
                }
            }
        }
    }

    // ── 官方预警（中国气象台）────────────────────────────────────────
    let mut warn_json: Vec<Value> = Vec::new();
    if let Ok(wv) = http_get_json(
        &format!("{base}/v7/warning/now?location={loc}&lang=zh"),
        Some(&token),
        5000,
    ) {
        if let Some(list) = wv.get("warning").and_then(|x| x.as_array()) {
            for w in list {
                let title = vstr(w, "title");
                let type_name = vstr(w, "typeName");
                let name = if !type_name.is_empty() {
                    type_name
                } else if !title.is_empty() {
                    clip_chars(&title, 10)
                } else {
                    "气象预警".to_string()
                };
                let level = vstr(w, "level");
                let color = vstr(w, "severityColor");
                let text_w = vstr(w, "text");
                let sender = vstr(w, "sender");
                let why = if !text_w.is_empty() {
                    let c = clip_chars(&text_w, 36);
                    if sender.is_empty() {
                        c
                    } else {
                        format!("{sender}：{c}")
                    }
                } else if !title.is_empty() {
                    clip_chars(&title, 36)
                } else {
                    String::new()
                };
                warn_json.push(json!({
                    "level": qw_warn_level(&color, &level, &title),
                    "name": name,
                    "why": why,
                }));
            }
        }
    }

    let aqi = qweather_aqi(&base, &token, wx);

    let hourly_icon = hourly_code(base_icon, &rain);

    Ok(json!({
        "provider": "qweather",
        "code": hourly_icon,
        "qw_icon": icon_code,
        "desc": if text.is_empty() { "未知".to_string() } else { text },
        "temp_c": temp.round() as i64,
        "feels_c": feels.round() as i64,
        "wind": (wind_ms * 10.0).round() / 10.0,
        "tmax": tmax,
        "tmin": tmin,
        "place": wx.place,
        "rain": rain,
        "hours": hours,
        "days": days,
        "warn": warn_json,
        "aqi": aqi,
        "alert_kind": "官方",
        "source": if warn_json.is_empty() {
            "和风天气 · 中国气象台官方数据（当前无生效预警）"
        } else {
            "和风天气 · 中国气象台官方预警"
        },
    }))
}

// ───────────────────────────── Open-Meteo 兜底 ─────────────────────────────

fn fetch_open_meteo(lat: f64, lon: f64, place: &str) -> Result<Value, String> {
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
        "hours": hours,
        "days": days,
        "warn": warn_json,
        "aqi": Value::Null,
        "alert_kind": "推算",
        "source": "Open-Meteo（预警按气温/降水/风速推算）",
    }))
}

/// 给设置页用：测试和风连接（不看 source 开关，直接按和风凭据有没有效来说话）
pub fn test_connection(wx: &WxCfg) -> Result<Value, String> {
    // 清掉 token 缓存，确保测的是"现在这份凭据 + 私钥"
    if let Ok(mut c) = token_cache().lock() {
        *c = None;
    }
    let v = fetch_qweather(wx)?;
    Ok(json!({
        "ok": true,
        "summary": format!("连接成功 · {} {}°（{}）", v["desc"], v["temp_c"], v["source"]),
        "warns": v["warn"].as_array().map(|a| a.len()).unwrap_or(0),
        "aqi": v["aqi"],
    }))
}

/// 给设置页用：和风 GeoAPI 城市搜索（改名/换城市）
pub fn geo_search(wx: &WxCfg, query: &str) -> Result<Value, String> {
    let qw = &wx.qweather;
    if qw.kid.trim().is_empty() || qw.sub.trim().is_empty() || qw.host.trim().is_empty() {
        return Err("先填好和风凭据（凭据 ID / 项目 ID / API Host）再搜索".into());
    }
    let q = query.trim();
    if q.is_empty() {
        return Err("输入城市名再搜".into());
    }
    let base = qweather_base(qw)?;
    let token = qweather_token(qw)?;
    let v = http_get_json(
        &format!("{base}/geo/v2/city/lookup?location={}&number=8&lang=zh", url_escape(q)),
        Some(&token),
        6000,
    )?;
    qw_check_code("城市搜索", &v)?;
    let mut out = Vec::new();
    if let Some(list) = v.get("location").and_then(|x| x.as_array()) {
        for loc in list {
            let name = vstr(loc, "name");
            let adm1 = vstr(loc, "adm1");
            let adm2 = vstr(loc, "adm2");
            let (Some(lat), Some(lon)) = (vf(loc, "lat"), vf(loc, "lon")) else {
                continue;
            };
            let region = if adm1.is_empty() {
                adm2.clone()
            } else {
                adm1.clone()
            };
            let label = if region.is_empty() || region == name {
                name.clone()
            } else {
                format!("{region} · {name}")
            };
            out.push(json!({
                "label": label,
                "name": name,
                "adm1": adm1,
                "adm2": adm2,
                "lat": lat,
                "lon": lon,
                "id": vstr(loc, "id"),
            }));
        }
    }
    Ok(Value::Array(out))
}

impl Module for Weather {
    fn id(&self) -> &'static str {
        "weather"
    }
    fn title(&self) -> &'static str {
        "天气"
    }
    fn interval(&self) -> Duration {
        match fault() {
            Fault::None => Duration::from_secs(15 * 60),
            _ => Duration::from_secs(4),
        }
    }
    fn cost(&self) -> Cost {
        Cost::THREAD
    }

    /// 走网络，默认 800ms 会误伤：给它 9s（和风多接口串行 + 兜底）
    fn budget(&self) -> Duration {
        Duration::from_millis(9000)
    }

    fn fetch(&self) -> Result<Value, String> {
        let n = self.calls.fetch_add(1, Ordering::SeqCst);
        match fault() {
            Fault::Always => return Err("数据源未接（故障注入：weather-hard）".into()),
            Fault::AfterFirst if n > 0 => {
                return Err("数据源未接（故障注入：weather，第二次刷新起）".into())
            }
            _ => {}
        }

        let wx = {
            let cfg = self.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
            cfg.weather.clone()
        };

        let want_qw = wx.source != "open-meteo";
        let mut fallback_reason: Option<String> = None;

        if want_qw {
            match fetch_qweather(&wx) {
                Ok(v) => return Ok(v),
                Err(e) => {
                    crate::log_line(&format!("[weather] 和风天气不可用，回退 Open-Meteo：{e}"));
                    fallback_reason = Some(e);
                }
            }
        }

        let mut v = fetch_open_meteo(wx.lat, wx.lon, &wx.place)?;
        if let Some(reason) = fallback_reason {
            v["fallback_reason"] = Value::String(reason.clone());
            v["source"] = Value::String(format!(
                "Open-Meteo 兜底（和风：{reason}）· 预警按气温/降水/风速推算"
            ));
        }
        Ok(v)
    }
}

pub fn module(cfg: CfgHandle) -> Box<dyn Module> {
    Box::new(Weather {
        cfg,
        calls: AtomicU32::new(0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Verifier, VerifyingKey};

    #[test]
    fn rain_levels_follow_hourly_mm() {
        assert_eq!(rain_level(0.4), 1);
        assert_eq!(rain_level(2.49), 1);
        assert_eq!(rain_level(2.5), 2);
        assert_eq!(rain_level(7.9), 2);
        assert_eq!(rain_level(8.0), 3);
        assert_eq!(rain_level(16.0), 4);
        assert_eq!(level_text(3), "大雨");
    }

    #[test]
    fn ice_warning_needs_cold_and_wet() {
        // 冷 + 有雨 → 有蓝警
        let w = warnings(-3.0, -6.0, 2.0, 1.2);
        assert!(w.iter().any(|(l, n, _)| l == "blue" && *n == "道路结冰"));
        // 冷但不下雨 → 不报结冰
        let w = warnings(-8.0, -12.0, 1.0, 0.0);
        assert!(!w.iter().any(|(_, n, _)| *n == "道路结冰"));
        // 下雨但不冷 → 不报结冰
        let w = warnings(18.0, 15.0, 1.0, 6.0);
        assert!(!w.iter().any(|(_, n, _)| *n == "道路结冰"));
    }

    #[test]
    fn heavy_rain_escalates_color() {
        let w = warnings(20.0, 18.0, 1.0, 20.0);
        assert_eq!(w[0].0, "orange");
        let w = warnings(20.0, 18.0, 1.0, 40.0);
        assert_eq!(w[0].0, "red");
    }

    #[test]
    fn wind_and_heat_thresholds() {
        assert!(warnings(10.0, 5.0, 11.0, 0.0)
            .iter()
            .any(|(_, n, _)| *n == "大风"));
        assert!(!warnings(10.0, 5.0, 9.0, 0.0)
            .iter()
            .any(|(_, n, _)| *n == "大风"));
        assert!(warnings(36.0, 30.0, 1.0, 0.0)
            .iter()
            .any(|(_, n, _)| *n == "高温"));
    }

    #[test]
    fn weekday_names_line_up_with_the_calendar() {
        // 1970-01-01 是周四（这是格里历的既有事实，用它当锚点）
        assert_eq!(weekday_cn("1970-01-01"), "周四");
        // 2026-12-22 是周二
        assert_eq!(weekday_cn("2026-12-22"), "周二");
        // 2026-12-27 是周日
        assert_eq!(weekday_cn("2026-12-27"), "周日");
        // 解析不了就给空串，不猜
        assert_eq!(weekday_cn("2026/12/22"), "");
    }

    #[test]
    fn forecast_url_requests_wind_in_meters_per_second() {
        let u = forecast_url(46.7, 82.9);
        assert!(u.contains("wind_speed_unit=ms"), "风速单位必须是 m/s：{u}");
        assert!(u.contains("latitude=46.7"));
        assert!(u.contains("longitude=82.9"));
    }

    #[test]
    fn heavy_snow_stays_snow_on_the_badge() {
        let snow = json!({ "level": 3, "snow": true });
        let rain = json!({ "level": 3, "snow": false });
        assert_eq!(hourly_code("snow", &Some(snow)), "snow");
        assert_eq!(hourly_code("sun", &Some(rain)), "rain3");
        assert_eq!(hourly_code("sun", &None), "sun");
        assert_eq!(
            hourly_code("sun", &Some(json!({ "level": 1, "snow": true }))),
            "sun"
        );
    }

    #[test]
    fn daily_dates_reads_only_strings() {
        let d = json!({ "time": ["2026-12-22", "2026-12-23"] });
        assert_eq!(daily_dates(&d), vec!["2026-12-22", "2026-12-23"]);
        assert!(daily_dates(&json!({})).is_empty());
    }

    // ── V3：和风 JWT / 图标映射 / 预警分色 ────────────────────────────

    #[test]
    fn jwt_has_eddsa_header_claims_and_valid_signature() {
        let key = SigningKey::from_bytes(&[7u8; 32]);
        let now = 1_795_000_000u64;
        let tok = sign_jwt(&key, "TCWHB4R3N5", "PROJECT123", now);
        let parts: Vec<&str> = tok.split('.').collect();
        assert_eq!(parts.len(), 3, "JWT 必须是三段");
        assert!(!parts[0].contains('=') && !parts[1].contains('='), "base64url 不带 padding");

        let dec = |s: &str| {
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(s)
                .expect("base64url 可解码")
        };
        let header: Value = serde_json::from_slice(&dec(parts[0])).unwrap();
        assert_eq!(header["alg"], "EdDSA");
        assert_eq!(header["kid"], "TCWHB4R3N5");
        let payload: Value = serde_json::from_slice(&dec(parts[1])).unwrap();
        assert_eq!(payload["sub"], "PROJECT123");
        assert_eq!(payload["iat"], now - 30);
        assert_eq!(payload["exp"], now + 900);

        let sig_bytes: [u8; 64] = dec(parts[2]).try_into().expect("Ed25519 签名 64 字节");
        let sig = ed25519_dalek::Signature::from_bytes(&sig_bytes);
        let vk = VerifyingKey::from(&key);
        assert!(vk
            .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig)
            .is_ok());
    }

    #[test]
    fn qweather_icons_map_to_our_set() {
        assert_eq!(map_qw_icon("100", "晴"), "sun");
        assert_eq!(map_qw_icon("150", "晴"), "sun");
        assert_eq!(map_qw_icon("101", "多云"), "partly");
        assert_eq!(map_qw_icon("104", "阴"), "overcast");
        assert_eq!(map_qw_icon("302", "雷阵雨"), "thunder");
        assert_eq!(map_qw_icon("305", "小雨"), "rain1");
        assert_eq!(map_qw_icon("306", "中雨"), "rain2");
        assert_eq!(map_qw_icon("307", "大雨"), "rain3");
        assert_eq!(map_qw_icon("308", "暴雨"), "rain4");
        assert_eq!(map_qw_icon("400", "小雪"), "snow");
        assert_eq!(map_qw_icon("404", "雨夹雪"), "snow");
        assert_eq!(map_qw_icon("500", "薄雾"), "fog");
        assert_eq!(map_qw_icon("313", "冻雨"), "ice");
        // 代码认不出时按文字
        assert_eq!(map_qw_icon("999", "雷阵雨伴有冰雹"), "thunder");
        assert_eq!(map_qw_icon("", "晴"), "sun");
    }

    #[test]
    fn warnings_colors_map_to_chips() {
        assert_eq!(qw_warn_level("Red", "红色", ""), "red");
        assert_eq!(qw_warn_level("orange", "", ""), "orange");
        assert_eq!(qw_warn_level("", "黄色", ""), "yellow");
        assert_eq!(qw_warn_level("Blue", "蓝色", ""), "blue");
        assert_eq!(qw_warn_level("White", "", ""), "blue");
    }

    #[test]
    fn qweather_base_normalizes_host() {
        let mut q = QWeatherCfg {
            host: " https://abc.re.qweatherapi.com/ ".into(),
            ..Default::default()
        };
        assert_eq!(qweather_base(&q).unwrap(), "https://abc.re.qweatherapi.com");
        q.host = "abc.re.qweatherapi.com".into();
        assert_eq!(qweather_base(&q).unwrap(), "https://abc.re.qweatherapi.com");
        q.host = "".into();
        assert!(qweather_base(&q).is_err());
    }

    #[test]
    fn missing_credentials_fall_back_instead_of_faking_qweather() {
        let mut wx = WxCfg::default();
        wx.qweather.sub.clear();
        wx.qweather.host.clear();
        // 凭据不全 → 和风直接报错（调用方据此回退 Open-Meteo）
        let err = fetch_qweather(&wx).unwrap_err();
        assert!(err.contains("未填完整"), "错误要说清缺什么：{err}");
    }

    #[test]
    fn url_escape_handles_chinese_city_names() {
        let s = url_escape("塔城");
        assert!(s.starts_with('%'), "中文要转义：{s}");
        assert_eq!(url_escape("Bei Jing-1_2.3~"), "Bei%20Jing-1_2.3~");
    }
}