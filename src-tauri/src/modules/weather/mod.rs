use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::engine::clock::{self, LocalTime};
use crate::engine::config::WxCfg;
use crate::engine::module::{Cost, Module};

mod parse;
mod qweather;
mod fetch_qw;
mod openmeteo;

use parse::{url_escape, vf, vstr};
use qweather::{qw_check_code, qw_get, qweather_base, qweather_token, require_qweather, token_cache};
use fetch_qw::fetch_qweather;
use openmeteo::fetch_open_meteo;

#[cfg(test)]
mod tests;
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
            Fault::None => {
                // 刷新节奏参考配置的 refresh_min（分钟）；取不到或越界时按 60 分钟兜底
                let mins = self
                    .cfg
                    .lock()
                    .ok()
                    .map(|c| c.weather.refresh_min)
                    .filter(|&m| (5..=1440).contains(&m))
                    .unwrap_or(60);
                Duration::from_secs(mins as u64 * 60)
            }
            _ => Duration::from_secs(4),
        }
    }
    fn cost(&self) -> Cost {
        Cost::THREAD
    }

    /// 走网络，默认 800ms 会误伤：和风实时接口超时 6s + 兜底 Open-Meteo 超时 6s 最坏串行 12s，
    /// 预算给 14s（留 2s 抖动余量），避免兜底马上成功却被框架 9s 超时提前丢弃。
    fn budget(&self) -> Duration {
        Duration::from_millis(14_000)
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
                    Ok(v) => return Ok(attach_prefs(v, &wx)),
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
        Ok(attach_prefs(v, &wx))
    }
}

/// 把天气模块自身的偏好（单位 / 预警提醒 / 刷新间隔）并进快照，供前端与提醒逻辑使用。
fn attach_prefs(mut v: Value, wx: &WxCfg) -> Value {
    v["unit"] = json!(wx.unit);
    v["alert_notify"] = json!(wx.alert_notify);
    v["refresh_min"] = json!(wx.refresh_min);
    v
}

pub fn module(cfg: CfgHandle) -> Box<dyn Module> {
    Box::new(Weather {
        cfg,
        calls: AtomicU32::new(0),
    })
}
