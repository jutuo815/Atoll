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
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::engine::clock::{self, LocalTime};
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

// ───────────────────────── 和风省流：分接口缓存 / 调用计数 / 软熔断 ─────────────────────────

const QUOTA_LIMIT: u32 = 1000;
const QUOTA_SOFT: u32 = 850;
const QUOTA_HARD: u32 = 980;
const AQI_MEM_TTL: u64 = 24 * 3600;
const CACHE_VERSION: u32 = 1;
const MANUAL_REFRESH_COOLDOWN_MS: i64 = 60_000;

static QUOTA_LOCK: Mutex<()> = Mutex::new(());
static CACHE_LOCK: Mutex<()> = Mutex::new(());
static MANUAL_REFRESH_AT: Mutex<Option<i64>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Now,
    Warn,
    Hourly,
    Aqi,
    Daily,
    Minutely,
}

impl Part {
    #[cfg(test)]
    const ALL: [Part; 6] = [
        Part::Now,
        Part::Warn,
        Part::Hourly,
        Part::Aqi,
        Part::Daily,
        Part::Minutely,
    ];

    fn key(self) -> &'static str {
        match self {
            Part::Now => "now",
            Part::Warn => "warn",
            Part::Hourly => "hourly",
            Part::Aqi => "aqi",
            Part::Daily => "daily",
            Part::Minutely => "minutely",
        }
    }

    fn from_key(k: &str) -> Option<Part> {
        match k {
            "now" => Some(Part::Now),
            "warn" => Some(Part::Warn),
            "hourly" => Some(Part::Hourly),
            "aqi" => Some(Part::Aqi),
            "daily" => Some(Part::Daily),
            "minutely" => Some(Part::Minutely),
            _ => None,
        }
    }
}

/// 落盘时按「数据」重建 fetched_at：timestamp 表示这份数据是什么时候取得的，
/// 不能从旧缓存里单独合并（否则新数据配旧时间，会一直被误判过期反复请求）。
fn fetched_from_data(data: &BTreeMap<String, Value>) -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    for key in data.keys() {
        if let Some(p) = Part::from_key(key) {
            let ts = data
                .get(key)
                .and_then(|v| v.get("_fetched"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            out.insert(p.key().to_string(), ts);
        }
    }
    out
}

fn stamp_part(_part: Part, now: u64, v: &mut Value) {
    if let Some(o) = v.as_object_mut() {
        o.insert("_fetched".into(), Value::from(now));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum QuotaMode {
    Normal,
    Saving,
    Halted,
}

impl QuotaMode {
    fn as_str(self) -> &'static str {
        match self {
            QuotaMode::Normal => "normal",
            QuotaMode::Saving => "saving",
            QuotaMode::Halted => "halted",
        }
    }
}

fn quota_mode(count: u32) -> QuotaMode {
    if count >= QUOTA_HARD {
        QuotaMode::Halted
    } else if count >= QUOTA_SOFT {
        QuotaMode::Saving
    } else {
        QuotaMode::Normal
    }
}

fn is_daytime(hour: u16) -> bool {
    (7..23).contains(&hour)
}

/// 分接口 TTL（秒）。白天 07:00–23:00，夜间 23:00–07:00 降频；
/// 850 次省流模式只保留实时天气 60 分钟一次；980 次停用全部和风请求。
fn part_ttl_secs(part: Part, hour: u16, mode: QuotaMode) -> u64 {
    if mode == QuotaMode::Halted {
        return u64::MAX;
    }
    if mode == QuotaMode::Saving {
        return if part == Part::Now { 3600 } else { u64::MAX };
    }
    let day = is_daytime(hour);
    match part {
        Part::Now => {
            if day {
                30 * 60
            } else {
                60 * 60
            }
        }
        Part::Warn => {
            if day {
                30 * 60
            } else {
                60 * 60
            }
        }
        Part::Hourly => {
            if day {
                60 * 60
            } else {
                120 * 60
            }
        }
        Part::Aqi => {
            if day {
                120 * 60
            } else {
                180 * 60
            }
        }
        Part::Daily => 6 * 3600,
        Part::Minutely => {
            if day {
                20 * 60
            } else {
                30 * 60
            }
        }
    }
}

fn is_fresh(fetched_at: Option<u64>, now: u64, ttl: u64) -> bool {
    match fetched_at {
        Some(t) => now.saturating_sub(t) < ttl,
        None => false,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
struct LocCache {
    #[serde(default)]
    fetched_at: BTreeMap<String, u64>,
    #[serde(default)]
    data: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq, Eq)]
struct AqiMem {
    kind: String,
    at: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
struct WeatherCacheFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    locations: BTreeMap<String, LocCache>,
    #[serde(default)]
    aqi_endpoint: Option<AqiMem>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
struct QuotaFile {
    #[serde(default)]
    date: String,
    #[serde(default)]
    count: u32,
}

fn date_str(t: &LocalTime) -> String {
    format!("{:04}-{:02}-{:02}", t.year, t.month, t.day)
}

fn location_key(wx: &WxCfg) -> String {
    format!("{:.4},{:.4}", wx.lat, wx.lon)
}

fn write_json_file(path: &Path, value: &Value) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let Ok(body) = serde_json::to_string_pretty(value) else {
        return;
    };
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, body.as_bytes()).is_ok() {
        if std::fs::rename(&tmp, path).is_ok() {
            return;
        }
        let _ = std::fs::remove_file(&tmp);
    }
    let _ = std::fs::write(path, body.as_bytes());
}

fn read_json_file<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let body = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&body).ok()
}

fn load_cache_at(path: &Path) -> WeatherCacheFile {
    let mut c: WeatherCacheFile = read_json_file(path).unwrap_or_default();
    if c.version == 0 {
        c.version = CACHE_VERSION;
    }
    c
}

fn save_cache_at(path: &Path, cache: &WeatherCacheFile) {
    if let Ok(v) = serde_json::to_value(cache) {
        write_json_file(path, &v);
    }
}

fn load_quota_at(path: &Path, today: &str) -> QuotaFile {
    match read_json_file::<QuotaFile>(path) {
        Some(q) if q.date == today => q,
        _ => QuotaFile {
            date: today.to_string(),
            count: 0,
        },
    }
}

fn reserve_quota_at(path: &Path, today: &str) -> Result<u32, String> {
    let mut q = load_quota_at(path, today);
    if q.count >= QUOTA_HARD {
        return Err(format!(
            "今日和风调用已达 {QUOTA_HARD} 次软上限，已暂停请求（次日 00:00 自动恢复）"
        ));
    }
    q.count += 1;
    if let Ok(v) = serde_json::to_value(&q) {
        write_json_file(path, &v);
    }
    Ok(q.count)
}

fn quota_snapshot_at(path: &Path, today: &str) -> QuotaFile {
    load_quota_at(path, today)
}

/// 今日已用的和风调用次数（跨天自动归零，只读）
fn quota_today_count() -> u32 {
    let t = clock::now();
    let today = date_str(&t);
    let path = crate::engine::paths::weather_quota_file();
    let _g = QUOTA_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    quota_snapshot_at(&path, &today).count
}

/// 每次真正发出的和风 HTTP 请求前调用：计数 +1，达到 980 后拒绝继续发请求
fn reserve_qweather_call() -> Result<u32, String> {
    let today = date_str(&clock::now());
    let path = crate::engine::paths::weather_quota_file();
    let _g = QUOTA_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    reserve_quota_at(&path, &today)
}

/// 给设置页显示今日调用量与当前保护状态
pub fn quota_info() -> Value {
    let t = clock::now();
    let today = date_str(&t);
    let path = crate::engine::paths::weather_quota_file();
    let q = {
        let _g = QUOTA_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        quota_snapshot_at(&path, &today)
    };
    let mode = quota_mode(q.count);
    json!({
        "date": q.date,
        "count": q.count,
        "limit": QUOTA_LIMIT,
        "soft_limit": QUOTA_SOFT,
        "hard_limit": QUOTA_HARD,
        "mode": mode.as_str(),
        "remaining": QUOTA_LIMIT.saturating_sub(q.count),
    })
}

fn manual_cooldown_allowed(last_ms: Option<i64>, now_ms: i64) -> bool {
    match last_ms {
        Some(t) => now_ms.saturating_sub(t) >= MANUAL_REFRESH_COOLDOWN_MS,
        None => true,
    }
}

/// 手动刷新按钮的 60 秒防抖冷却
pub fn manual_refresh_guard() -> Result<(), String> {
    let now = clock::unix_ms();
    let mut g = MANUAL_REFRESH_AT
        .lock()
        .map_err(|_| "刷新冷却锁坏了".to_string())?;
    if !manual_cooldown_allowed(*g, now) {
        return Err("刚更新过 · 请稍后再试".into());
    }
    *g = Some(now);
    Ok(())
}

fn part_due(loc: &LocCache, part: Part, now: u64, hour: u16, mode: QuotaMode) -> bool {
    if mode == QuotaMode::Halted {
        return false;
    }
    if mode == QuotaMode::Saving && part != Part::Now {
        return false;
    }
    let ttl = part_ttl_secs(part, hour, mode);
    if ttl == u64::MAX {
        return false;
    }
    !is_fresh(loc.fetched_at.get(part.key()).copied(), now, ttl)
}

/// 本轮需要请求的子接口（用于审计 / 单测；晴天 minutely_ok=false 时跳过 minutely）
#[cfg(test)]
fn due_parts(
    loc: &LocCache,
    now: u64,
    hour: u16,
    mode: QuotaMode,
    minutely_ok: bool,
) -> Vec<Part> {
    if mode == QuotaMode::Halted {
        return Vec::new();
    }
    Part::ALL
        .iter()
        .copied()
        .filter(|&p| {
            if p == Part::Minutely && !minutely_ok {
                return false;
            }
            part_due(loc, p, now, hour, mode)
        })
        .collect()
}

fn now_triggers_minutely(now_raw: Option<&Value>) -> bool {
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

fn pop_first6_24h(hourly_raw: Option<&Value>) -> f64 {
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

fn minutely_worth(data: &BTreeMap<String, Value>) -> bool {
    now_triggers_minutely(data.get("now")) || pop_first6_24h(data.get("hourly")) >= 20.0
}

fn b64url(data: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(data)
}

/// 用一把已解析的 Ed25519 私钥签和风天气要求的 JWT（EdDSA）
/// 官方 payload：iss=开发者 ID（Q 开头）、sub=项目 ID、iat、exp（见身份认证文档）
fn sign_jwt(key: &SigningKey, kid: &str, iss: &str, sub: &str, now: u64) -> String {
    let header = json!({ "alg": "EdDSA", "kid": kid.trim() }).to_string();
    let payload = json!({
        "iss": iss.trim(),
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

fn sign_jwt_with_pem(pem: &str, kid: &str, iss: &str, sub: &str, now: u64) -> Result<String, String> {
    let key = parse_private_pem(pem)?;
    Ok(sign_jwt(&key, kid, iss, sub, now))
}

type TokenCache = Option<(String, u64, String, String, String)>; // token, refresh_at, kid, iss, sub

fn token_cache() -> &'static Mutex<TokenCache> {
    static CACHE: std::sync::OnceLock<Mutex<TokenCache>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

fn qweather_token(qw: &QWeatherCfg) -> Result<String, String> {
    let now = epoch_secs();
    {
        let cache = token_cache().lock().map_err(|_| "token 锁坏了".to_string())?;
        if let Some((tok, refresh_at, kid, iss, sub)) = cache.as_ref() {
            if now + 30 < *refresh_at
                && kid == qw.kid.trim()
                && iss == qw.developer_id.trim()
                && sub == qw.sub.trim()
            {
                return Ok(tok.clone());
            }
        }
    }
    let pem_path = crate::engine::paths::qweather_key_file();
    let pem = std::fs::read_to_string(&pem_path).map_err(|e| {
        format!(
            "读不到和风私钥 {}（{e}）：把 Ed25519 私钥放到这个位置，再填好开发者 ID / 凭据 ID / 项目 ID / API Host",
            pem_path.display()
        )
    })?;
    let token = sign_jwt_with_pem(&pem, &qw.kid, &qw.developer_id, &qw.sub, now)?;
    let mut cache = token_cache().lock().map_err(|_| "token 锁坏了".to_string())?;
    *cache = Some((
        token.clone(),
        now + 720, // 15 分钟有效，提前 ~3 分钟续签
        qw.kid.trim().to_string(),
        qw.developer_id.trim().to_string(),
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
            Err(qw_auth_hint(code, &detail))
        }
        Err(e) => Err(format!("请求失败：{e}")),
    }
}

fn qw_auth_hint(code: u16, detail: &str) -> String {
    if code == 401 {
        return format!(
            "HTTP 401 认证失败：请核对「开发者 ID（iss）/ 凭据 ID（kid）/ 项目 ID（sub）/ API Host」是否与这把 Ed25519 私钥（即已上传到和风控制台的公钥）属于同一套，且凭据已启用（服务端原文：{detail}）"
        );
    }
    format!("HTTP {code}：{detail}")
}

/// 和风请求统一出口：先占用一次当日配额（实际发出即计数），达到 980 后直接拒绝
fn qw_get(url: &str, token: &str, timeout_ms: u64) -> Result<Value, String> {
    reserve_qweather_call()?;
    http_get_json(url, Some(token), timeout_ms)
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

fn parse_aqi_v7(v: &Value) -> Option<Value> {
    let now = v.get("now")?;
    let aqi = vf(now, "aqi")?;
    Some(json!({
        "aqi": aqi.round() as i64,
        "category": vstr(now, "category"),
        "level": vstr(now, "level"),
    }))
}

fn parse_aqi_v1(v: &Value) -> Option<Value> {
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

/// AQI 端点选择 + 记忆（有效期 24 小时）：
/// 一旦确认新版 `/airquality/v1/current` 可用，下次直接走它，不再先白打一次失败的 `/v7/air/now`。
fn fetch_aqi_with<F>(
    mem: &mut Option<AqiMem>,
    now: u64,
    mut request: F,
) -> Option<Value>
where
    F: FnMut(&'static str) -> Result<Value, String>,
{
    let valid_kind = mem.as_ref().and_then(|m| {
        if now.saturating_sub(m.at) < AQI_MEM_TTL {
            Some(m.kind.as_str())
        } else {
            None
        }
    });
    let order: Vec<&'static str> = if valid_kind == Some("v1") {
        vec!["v1", "v7"]
    } else {
        vec!["v7", "v1"]
    };
    for kind in order {
        let Ok(v) = request(kind) else { continue };
        let parsed = if kind == "v7" {
            parse_aqi_v7(&v)
        } else {
            parse_aqi_v1(&v)
        };
        if let Some(out) = parsed {
            *mem = Some(AqiMem {
                kind: kind.to_string(),
                at: now,
            });
            return Some(out);
        }
    }
    None
}

fn qweather_aqi(
    base: &str,
    token: &str,
    wx: &WxCfg,
    now: u64,
    mem: &mut Option<AqiMem>,
) -> Option<Value> {
    let loc = format!("{:.2},{:.2}", wx.lon, wx.lat);
    fetch_aqi_with(mem, now, |kind| {
        if kind == "v7" {
            qw_get(
                &format!("{base}/v7/air/now?location={loc}&lang=zh"),
                token,
                5000,
            )
        } else {
            qw_get(
                &format!("{base}/airquality/v1/current/{:.4}/{:.4}", wx.lat, wx.lon),
                token,
                5000,
            )
        }
    })
}

/// 解析和风 `/v7/minutely/5m`：未来 2 小时、每 5 分钟一格。
/// 输出一句人话提醒（`text`），前端顶栏与面板直接显示；没有降水时 `text` 为空。
fn parse_nowcast(v: &Value, desc: &str, temp: f64) -> Option<Value> {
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

fn require_qweather(wx: &WxCfg) -> Result<(), String> {
    let qw = &wx.qweather;
    if !qw.enabled {
        return Err("和风天气未启用".into());
    }
    if qw.developer_id.trim().is_empty()
        || qw.kid.trim().is_empty()
        || qw.sub.trim().is_empty()
        || qw.host.trim().is_empty()
    {
        return Err("和风凭据未填完整（开发者 ID / 凭据 ID / 项目 ID / API Host）".into());
    }
    Ok(())
}

fn fetch_qweather(wx: &WxCfg) -> Result<Value, String> {
    require_qweather(wx)?;
    let qw = &wx.qweather;
    let now_t = clock::now();
    let now = epoch_secs();
    let today = date_str(&now_t);
    let quota_path = crate::engine::paths::weather_quota_file();
    let count_before = {
        let _g = QUOTA_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        quota_snapshot_at(&quota_path, &today).count
    };
    let mode = quota_mode(count_before);
    if mode == QuotaMode::Halted {
        return Err(format!(
            "今日和风调用已达 {QUOTA_HARD} 次软上限，已暂停请求并降级 Open-Meteo（次日 00:00 自动恢复）"
        ));
    }
    let base = qweather_base(qw)?;
    let token = qweather_token(qw)?;
    let url_loc = format!("{:.2},{:.2}", wx.lon, wx.lat);
    let key = location_key(wx);
    let cache_path = crate::engine::paths::weather_cache_file();
    // 同一把锁包住「读盘 → 请求 → 落盘」：并发刷新排队，不丢写入；
    // fetched_at 一律从数据里的 _fetched 重建，不单独合并旧时间戳
    let mut file = {
        let _g = CACHE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        load_cache_at(&cache_path)
    };
    let mut changed = false;
    let mut aqi_mem = file.aqi_endpoint.clone();
    let aqi_before = aqi_mem.clone();
    {
        let loc = file.locations.entry(key.clone()).or_default();

        // ── 实时（必选；仅过期时请求）────────────────────────────
        if part_due(loc, Part::Now, now, now_t.hour, mode) {
            let mut v = qw_get(
                &format!("{base}/v7/weather/now?location={url_loc}&lang=zh"),
                &token,
                6000,
            )?;
            qw_check_code("实时天气", &v)?;
            if v.get("now").is_none() {
                return Err("和风实时天气响应里没有 now".to_string());
            }
            stamp_part(Part::Now, now, &mut v);
            loc.data.insert(Part::Now.key().into(), v);
            loc.fetched_at.insert(Part::Now.key().into(), now);
            changed = true;
        }

        // ── 逐小时（24h，失败保留旧缓存，不让整页挂掉）────────────
        if part_due(
            loc,
            Part::Hourly,
            now,
            now_t.hour,
            quota_mode(quota_today_count()),
        ) {
            if let Ok(mut hv) = qw_get(
                &format!("{base}/v7/weather/24h?location={url_loc}&lang=zh"),
                &token,
                6000,
            ) {
                if qw_check_code("24小时预报", &hv).is_ok() {
                    stamp_part(Part::Hourly, now, &mut hv);
                    loc.data.insert(Part::Hourly.key().into(), hv);
                    loc.fetched_at.insert(Part::Hourly.key().into(), now);
                    changed = true;
                }
            }
        }

        // ── 7 天 ─────────────────────────────────────────────────
        if part_due(
            loc,
            Part::Daily,
            now,
            now_t.hour,
            quota_mode(quota_today_count()),
        ) {
            if let Ok(mut dv) = qw_get(
                &format!("{base}/v7/weather/7d?location={url_loc}&lang=zh"),
                &token,
                6000,
            ) {
                if qw_check_code("7天预报", &dv).is_ok() {
                    stamp_part(Part::Daily, now, &mut dv);
                    loc.data.insert(Part::Daily.key().into(), dv);
                    loc.fetched_at.insert(Part::Daily.key().into(), now);
                    changed = true;
                }
            }
        }

        // ── 官方预警（中国气象台）─────────────────────────────────
        if part_due(
            loc,
            Part::Warn,
            now,
            now_t.hour,
            quota_mode(quota_today_count()),
        ) {
            if let Ok(mut wv) = qw_get(
                &format!("{base}/v7/warning/now?location={url_loc}&lang=zh"),
                &token,
                5000,
            ) {
                stamp_part(Part::Warn, now, &mut wv);
                loc.data.insert(Part::Warn.key().into(), wv);
                loc.fetched_at.insert(Part::Warn.key().into(), now);
                changed = true;
            }
        }

        // ── AQI（记住有效端点，24h 内不再先白打失败接口）─────────
        if part_due(
            loc,
            Part::Aqi,
            now,
            now_t.hour,
            quota_mode(quota_today_count()),
        ) {
            if let Some(mut v) = qweather_aqi(&base, &token, wx, now, &mut aqi_mem) {
                stamp_part(Part::Aqi, now, &mut v);
                loc.data.insert(Part::Aqi.key().into(), v);
                loc.fetched_at.insert(Part::Aqi.key().into(), now);
                changed = true;
            }
        }

        // ── 分钟级降水：仅雨雪/阴雾或未来 6 小时降水概率 ≥20% 才请求 ─
        let want_minutely = minutely_worth(&loc.data);
        if !want_minutely {
            if loc.data.remove(Part::Minutely.key()).is_some() {
                changed = true;
            }
            loc.fetched_at.remove(Part::Minutely.key());
        } else if part_due(
            loc,
            Part::Minutely,
            now,
            now_t.hour,
            quota_mode(quota_today_count()),
        ) {
            if let Ok(mut mv) = qw_get(
                &format!("{base}/v7/minutely/5m?location={url_loc}&lang=zh"),
                &token,
                5000,
            ) {
                stamp_part(Part::Minutely, now, &mut mv);
                loc.data.insert(Part::Minutely.key().into(), mv);
                loc.fetched_at.insert(Part::Minutely.key().into(), now);
                changed = true;
            }
        }
    }
    if aqi_mem != aqi_before {
        changed = true;
    }
    file.aqi_endpoint = aqi_mem;
    if let Some(loc) = file.locations.get_mut(&key) {
        loc.fetched_at = fetched_from_data(&loc.data);
    }
    if changed {
        let _g = CACHE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        save_cache_at(&cache_path, &file);
    }
    let count_after = {
        let _g = QUOTA_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        quota_snapshot_at(&quota_path, &today).count
    };
    if count_after > count_before {
        crate::log_line(&format!(
            "[weather] 和风实际调用 {} 次（今日累计 {count_after}/{QUOTA_LIMIT}，模式 {}）",
            count_after - count_before,
            quota_mode(count_after).as_str()
        ));
    }

    let cache_loc = file
        .locations
        .get(&key)
        .ok_or_else(|| "天气缓存为空".to_string())?;

    // ── 实时 ────────────────────────────────────────────────────────
    let now_v = cache_loc
        .data
        .get(Part::Now.key())
        .ok_or_else(|| "缓存里没有和风实时天气".to_string())?;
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
    if let Some(hv) = cache_loc.data.get(Part::Hourly.key()) {
        if qw_check_code("24小时预报", hv).is_ok() {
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
    if let Some(dv) = cache_loc.data.get(Part::Daily.key()) {
        if qw_check_code("7天预报", dv).is_ok() {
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
    if let Some(wv) = cache_loc.data.get(Part::Warn.key()) {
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

    let aqi = cache_loc
        .data
        .get(Part::Aqi.key())
        .cloned()
        .filter(|v| !v.is_null())
        .unwrap_or(Value::Null);

    // ── 分钟级降水（未来 2 小时，每 5 分钟一格）──────────────────────
    // 仅雨雪/阴雾或未来 6 小时降水概率 ≥20% 时才会请求；缓存里的响应重新解析
    let nowcast = cache_loc
        .data
        .get(Part::Minutely.key())
        .and_then(|v| parse_nowcast(v, &text, temp));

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
        "nowcast": nowcast,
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
        "nowcast": Value::Null,
        "hours": hours,
        "days": days,
        "warn": warn_json,
        "aqi": Value::Null,
        "alert_kind": "推算",
        "source": "Open-Meteo（预警按气温/降水/风速推算，无分钟级降水）",
    }))
}

/// 给设置页用：测试和风连接（只打 1 次实时接口，尊重每日软熔断计数；不看 source 开关）
pub fn test_connection(wx: &WxCfg) -> Result<Value, String> {
    require_qweather(wx)?;
    if quota_mode(quota_today_count()) == QuotaMode::Halted {
        return Err(format!(
            "今日和风调用已达 {QUOTA_HARD} 次软上限，已暂停请求（次日 00:00 自动恢复）"
        ));
    }
    // 清掉 token 缓存，确保测的是"现在这份凭据 + 私钥"
    if let Ok(mut c) = token_cache().lock() {
        *c = None;
    }
    let qw = &wx.qweather;
    let base = qweather_base(qw)?;
    let token = qweather_token(qw)?;
    let loc = format!("{:.2},{:.2}", wx.lon, wx.lat);
    let v = qw_get(
        &format!("{base}/v7/weather/now?location={loc}&lang=zh"),
        &token,
        6000,
    )?;
    qw_check_code("实时天气", &v)?;
    let now = v
        .get("now")
        .ok_or_else(|| "和风实时天气响应里没有 now".to_string())?;
    let temp = vf(now, "temp").ok_or_else(|| "和风实时天气没有温度".to_string())?;
    let text = vstr(now, "text");
    Ok(json!({
        "ok": true,
        "summary": format!(
            "连接成功 · {} {}°（和风天气 · 实时接口）",
            if text.is_empty() { "未知" } else { &text },
            temp.round() as i64
        ),
        "warns": 0,
        "aqi": Value::Null,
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
    let v = qw_get(
        &format!("{base}/geo/v2/city/lookup?location={}&number=8&lang=zh", url_escape(q)),
        &token,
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
            if quota_mode(quota_today_count()) == QuotaMode::Halted {
                crate::log_line(&format!(
                    "[weather] 今日和风调用已达 {QUOTA_HARD} 次软上限，软熔断降级 Open-Meteo（次日 00:00 自动恢复）"
                ));
                fallback_reason = Some(format!(
                    "今日和风调用已达 {QUOTA_HARD} 次软上限，已暂停并切换 Open-Meteo（次日 00:00 自动恢复）"
                ));
            } else {
                match fetch_qweather(&wx) {
                    Ok(v) => return Ok(v),
                    Err(e) => {
                        crate::log_line(&format!("[weather] 和风天气不可用，回退 Open-Meteo：{e}"));
                        fallback_reason = Some(e);
                    }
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
    fn nowcast_says_when_snow_starts() {
        let v = json!({
            "summary": "20分钟后开始下雪",
            "minutely": [
                {"fxTime":"2026-12-22T10:00+08:00","precip":"0.0","type":"snow"},
                {"fxTime":"2026-12-22T10:05+08:00","precip":"0.0","type":"snow"},
                {"fxTime":"2026-12-22T10:10+08:00","precip":"0.0","type":"snow"},
                {"fxTime":"2026-12-22T10:15+08:00","precip":"0.0","type":"snow"},
                {"fxTime":"2026-12-22T10:20+08:00","precip":"0.3","type":"snow"}
            ]
        });
        let n = parse_nowcast(&v, "晴", 2.0).unwrap();
        assert_eq!(n["start_min"], 20);
        assert_eq!(n["kind"], "snow");
        assert_eq!(n["text"], "20 分钟后开始下雪");
        assert!(parse_nowcast(&json!({"minutely": []}), "晴", 2.0).is_none());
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
        let tok = sign_jwt(&key, "TCWHB4R3N5", "Q123456789", "PROJECT123", now);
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
        assert_eq!(payload["iss"], "Q123456789");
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

    // ── P1：和风省流（分接口 TTL / 磁盘缓存 / AQI 记忆 / 日计数 / 软熔断）──

    fn tmp_file(name: &str) -> std::path::PathBuf {
        use std::sync::atomic::AtomicU32;
        static SEQ: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "atoll-wx-test-{}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::SeqCst),
            name
        ));
        let _ = std::fs::create_dir_all(&dir);
        dir.join("state.json")
    }

    #[test]
    fn subpart_ttl_follows_day_night_and_saving_mode() {
        assert_eq!(part_ttl_secs(Part::Now, 12, QuotaMode::Normal), 1800);
        assert_eq!(part_ttl_secs(Part::Now, 2, QuotaMode::Normal), 3600);
        assert_eq!(part_ttl_secs(Part::Warn, 7, QuotaMode::Normal), 1800);
        assert_eq!(part_ttl_secs(Part::Warn, 23, QuotaMode::Normal), 3600);
        assert_eq!(part_ttl_secs(Part::Hourly, 12, QuotaMode::Normal), 3600);
        assert_eq!(part_ttl_secs(Part::Hourly, 6, QuotaMode::Normal), 7200);
        assert_eq!(part_ttl_secs(Part::Aqi, 12, QuotaMode::Normal), 7200);
        assert_eq!(part_ttl_secs(Part::Aqi, 23, QuotaMode::Normal), 10800);
        assert_eq!(part_ttl_secs(Part::Daily, 6, QuotaMode::Normal), 21600);
        assert_eq!(part_ttl_secs(Part::Daily, 22, QuotaMode::Normal), 21600);
        assert_eq!(part_ttl_secs(Part::Minutely, 12, QuotaMode::Normal), 1200);
        assert_eq!(part_ttl_secs(Part::Minutely, 2, QuotaMode::Normal), 1800);
        // 850 次后进入省流：只有实时天气 60 分钟一次
        assert_eq!(part_ttl_secs(Part::Now, 12, QuotaMode::Saving), 3600);
        assert_eq!(part_ttl_secs(Part::Hourly, 12, QuotaMode::Saving), u64::MAX);
        assert_eq!(part_ttl_secs(Part::Minutely, 12, QuotaMode::Halted), u64::MAX);
    }

    #[test]
    fn ttl_hit_and_expiry_only_request_expired_parts() {
        let mut loc = LocCache::default();
        loc.fetched_at.insert("now".into(), 1_000);
        loc.fetched_at.insert("hourly".into(), 1_000);

        // 30 分钟临界内：now 命中，不请求；hourly 命中，不请求；其余无缓存需请求
        let due_hit = due_parts(&loc, 2_799, 12, QuotaMode::Normal, false);
        assert_eq!(
            due_hit,
            vec![Part::Warn, Part::Aqi, Part::Daily],
            "未过期的现在/逐小时不应请求"
        );

        // 到 30 分钟整：只有 now 过期，其余仍命中
        let due_exp = due_parts(&loc, 2_800, 12, QuotaMode::Normal, false);
        assert!(due_exp.contains(&Part::Now));
        assert!(!due_exp.contains(&Part::Hourly), "逐小时 60 分钟 TTL 未到");

        // 夜间 now 60 分钟：同样的 30 分钟时刻仍然命中
        let due_night = due_parts(&loc, 2_800, 2, QuotaMode::Normal, false);
        assert!(!due_night.contains(&Part::Now), "夜间实况 60 分钟 TTL 内应命中");
        assert!(!due_night.contains(&Part::Hourly), "夜间逐小时 120 分钟 TTL 内应命中");
        assert!(due_night.contains(&Part::Aqi));
    }

    #[test]
    fn minutely_is_skipped_on_sunny_days_and_triggers_on_wet_or_pop() {
        let mut data = BTreeMap::new();
        data.insert(
            "now".into(),
            json!({"now": {"icon": "100", "text": "晴", "temp": "18"}}),
        );
        data.insert(
            "hourly".into(),
            json!({"hourly": [{"pop": "0"}, {"pop": "5"}, {"pop": "0"}]}),
        );
        assert!(!minutely_worth(&data), "大晴天不该触发分钟级降水");
        let due = due_parts(&LocCache::default(), 1_000, 12, QuotaMode::Normal, false);
        assert!(!due.contains(&Part::Minutely), "晴天跳过 minutely 请求");

        // 当前天气是雨 / 雪 / 雷 / 阴 / 雾 都触发
        for (icon, text) in [
            ("305", "小雨"),
            ("400", "小雪"),
            ("302", "雷阵雨"),
            ("104", "阴"),
            ("501", "雾"),
            ("999", "霾"),
        ] {
            data.insert("now".into(), json!({"now": {"icon": icon, "text": text}}));
            assert!(minutely_worth(&data), "{text} 应触发分钟级降水");
        }
        data.insert(
            "now".into(),
            json!({"now": {"icon": "100", "text": "晴"}}),
        );

        // 未来 6 小时最大降水概率 ≥20% 触发
        data.insert(
            "hourly".into(),
            json!({"hourly": [{"pop": "0"}, {"pop": "0"}, {"pop": "0"}, {"pop": "0"}, {"pop": "0"}, {"pop": "20"}]}),
        );
        assert!(minutely_worth(&data), "未来 6 小时 pop=20% 应触发");
        // 第 7 小时才 80% 不该触发前 6 小时判断
        data.insert(
            "hourly".into(),
            json!({"hourly": [{"pop": "0"}, {"pop": "0"}, {"pop": "0"}, {"pop": "0"}, {"pop": "0"}, {"pop": "0"}, {"pop": "80"}]}),
        );
        assert!(!minutely_worth(&data));
    }

    #[test]
    fn aqi_endpoint_memory_remembers_v1_for_24h() {
        let now = 1_000_000u64;
        let mut mem: Option<AqiMem> = None;
        let calls = std::cell::RefCell::new(Vec::<&'static str>::new());
        let mut req = |kind: &'static str| -> Result<Value, String> {
            calls.borrow_mut().push(kind);
            if kind == "v7" {
                Err("HTTP 403：套餐不含".into())
            } else {
                Ok(json!({
                    "indexes": [{"code": "cn-mee", "aqi": 42, "category": "优", "level": "1"}]
                }))
            }
        };

        let first = fetch_aqi_with(&mut mem, now, &mut req).unwrap();
        assert_eq!(first["aqi"], 42);
        assert_eq!(*calls.borrow(), vec!["v7", "v1"], "首次探测失败后回退 v1");
        let m = mem.clone().unwrap();
        assert_eq!(m.kind, "v1");
        assert_eq!(m.at, now);

        calls.borrow_mut().clear();
        let second = fetch_aqi_with(&mut mem, now + 3600, &mut req).unwrap();
        assert_eq!(second["aqi"], 42);
        assert_eq!(*calls.borrow(), vec!["v1"], "记住 v1 后不再先白打失败的 v7");
        assert_eq!(mem.as_ref().unwrap().at, now + 3600);

        calls.borrow_mut().clear();
        let _ = fetch_aqi_with(&mut mem, now + 3600 + AQI_MEM_TTL, &mut req).unwrap();
        assert_eq!(*calls.borrow(), vec!["v7", "v1"], "超过 24h 记忆过期，重新探测");

        // v7 可用时直接走 v7
        let mut mem2: Option<AqiMem> = None;
        let mut calls2: Vec<&'static str> = Vec::new();
        let mut req2 = |kind: &'static str| -> Result<Value, String> {
            calls2.push(kind);
            Ok(json!({"now": {"aqi": "88", "category": "良", "level": "2"}}))
        };
        let v7 = fetch_aqi_with(&mut mem2, now, &mut req2).unwrap();
        assert_eq!(v7["aqi"], 88);
        assert_eq!(calls2, vec!["v7"]);
    }

    #[test]
    fn disk_cache_survives_restart_and_switching_city_misses() {
        let path = tmp_file("cache");
        let mut file = WeatherCacheFile {
            version: CACHE_VERSION,
            ..Default::default()
        };
        let mut loc = LocCache::default();
        loc.fetched_at.insert("now".into(), 10_000);
        loc.fetched_at.insert("hourly".into(), 10_000);
        loc.fetched_at.insert("daily".into(), 10_000);
        loc.data.insert(
            "now".into(),
            json!({"now": {"icon": "100", "text": "晴", "temp": "18"}}),
        );
        loc.data.insert("hourly".into(), json!({"hourly": []}));
        loc.data.insert("daily".into(), json!({"daily": []}));
        let key = location_key(&WxCfg::default());
        file.locations.insert(key.clone(), loc);
        file.aqi_endpoint = Some(AqiMem {
            kind: "v1".into(),
            at: 10_000,
        });
        save_cache_at(&path, &file);

        // 模拟重启后重新读盘：未过期子接口不应请求
        let back = load_cache_at(&path);
        assert_eq!(back.version, CACHE_VERSION);
        assert_eq!(back.aqi_endpoint.as_ref().unwrap().kind, "v1");
        let l = back.locations.get(&key).unwrap();
        assert_eq!(l.data["now"]["now"]["temp"], "18");
        let due = due_parts(l, 10_600, 12, QuotaMode::Normal, false);
        assert!(!due.contains(&Part::Now));
        assert!(!due.contains(&Part::Hourly));
        assert!(!due.contains(&Part::Daily));
        assert!(due.contains(&Part::Aqi));

        // 换城市：key 变了，不能复用旧地点缓存
        let moved = WxCfg {
            lat: 31.23,
            lon: 121.47,
            ..Default::default()
        };
        assert_ne!(location_key(&moved), key);
        assert!(!back.locations.contains_key(&location_key(&moved)));
        assert!(due_parts(&LocCache::default(), 10_600, 12, QuotaMode::Normal, false)
            .contains(&Part::Now));
    }

    #[test]
    fn daily_quota_persists_resets_across_day_and_enforces_soft_breaker() {
        let path = tmp_file("quota");
        assert_eq!(reserve_quota_at(&path, "2026-12-22").unwrap(), 1);
        assert_eq!(reserve_quota_at(&path, "2026-12-22").unwrap(), 2);
        // 重新读盘不丢计数（重启不重复暴涨靠缓存；计数本身持久化）
        assert_eq!(quota_snapshot_at(&path, "2026-12-22").count, 2);
        // 跨天自动清零
        assert_eq!(quota_snapshot_at(&path, "2026-12-23").count, 0);
        assert_eq!(reserve_quota_at(&path, "2026-12-23").unwrap(), 1);

        // 849 → 850：进入省流模式（仅 now，60 分钟）
        let q = QuotaFile {
            date: "2026-12-24".into(),
            count: 849,
        };
        write_json_file(&path, &serde_json::to_value(&q).unwrap());
        assert_eq!(quota_mode(849), QuotaMode::Normal);
        assert_eq!(reserve_quota_at(&path, "2026-12-24").unwrap(), 850);
        assert_eq!(quota_mode(850), QuotaMode::Saving);

        let mut loc = LocCache::default();
        assert_eq!(
            due_parts(&loc, 1_000, 12, QuotaMode::Saving, true),
            vec![Part::Now],
            "省流模式暂停其余 5 个子接口"
        );
        loc.fetched_at.insert("now".into(), 1_000);
        assert!(
            due_parts(&loc, 2_800, 12, QuotaMode::Saving, true).is_empty(),
            "省流模式 now TTL=60 分钟，30 分钟时不再请求"
        );
        assert_eq!(
            due_parts(&loc, 4_600, 12, QuotaMode::Saving, true),
            vec![Part::Now],
            "省流模式 now 60 分钟后才请求"
        );

        // 979 → 980：暂停全部和风请求
        let q = QuotaFile {
            date: "2026-12-24".into(),
            count: 979,
        };
        write_json_file(&path, &serde_json::to_value(&q).unwrap());
        assert_eq!(reserve_quota_at(&path, "2026-12-24").unwrap(), 980);
        assert_eq!(quota_mode(980), QuotaMode::Halted);
        assert!(reserve_quota_at(&path, "2026-12-24").is_err());
        assert!(due_parts(&LocCache::default(), 0, 12, QuotaMode::Halted, true).is_empty());
        // 次日 00:00 后自然恢复
        assert_eq!(reserve_quota_at(&path, "2026-12-25").unwrap(), 1);
    }

    #[test]
    fn manual_refresh_has_60s_cooldown() {
        assert!(manual_cooldown_allowed(None, 10_000));
        assert!(!manual_cooldown_allowed(Some(10_000), 10_000 + 59_999));
        assert!(manual_cooldown_allowed(Some(10_000), 10_000 + 60_000));
    }
}