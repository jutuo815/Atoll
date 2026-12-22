// 天气：Open-Meteo（免费、不要 key、按经纬度取）
//
// 取三类数据拼成"够用的天气页"：
//   current  —— 现在：温度、体感、天气码、风速
//   hourly   —— 未来 24 小时：降水、降水概率、天气码、温度（用来算"几小时后下雨、下多大"）
//   daily    —— 今天：最高/最低温
//
// 雨的强度按国标小时雨量分档（mm/h）：<2.5 小、<8 中、<16 大、≥16 暴雨。
// 图标上"云下面几滴"就是这一档的数字（1~4 滴）。
//
// 预警：Open-Meteo **没有中国气象台的预警**（官方预警要接和风/彩云/高德这类要 key 的服务）。
// 所以这里的「道路结冰 / 降雨 / 大风 / 高温」一律标成**推算**，并在页脚写清来源；
// 不冒充官方发布。以后填了 key，把 warnings 换成官方接口即可，前端不用动。
//
// 失败（断网、超时）返回 Err：框架保留上一次成功的数据，图标停在上一状态，不会变灰。

use serde_json::{json, Value};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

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
fn describe(code: u32) -> (&'static str, &'static str) {
    match code {
        0 => ("sun", "晴"),
        1 => ("sun", "少云"),
        2 => ("cloud", "多云"),
        3 => ("cloud", "阴"),
        45 | 48 => ("fog", "雾"),
        51 | 53 | 55 | 56 | 57 => ("rain1", "毛毛雨"),
        61 | 63 | 65 => ("rain2", "雨"),
        66 | 67 => ("rain2", "冻雨"),
        71 | 73 | 75 => ("snow", "雪"),
        77 => ("snow", "米雪"),
        80..=82 => ("rain2", "阵雨"),
        85 | 86 => ("snow", "阵雪"),
        95 => ("thunder", "雷阵雨"),
        96 | 99 => ("thunder", "雷暴冰雹"),
        _ => ("cloud", "未知"),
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

    /// 走网络，默认 800ms 会误伤：给它 7s（ureq 自己 6s 断，留一点余量）
    fn budget(&self) -> Duration {
        Duration::from_millis(7000)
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

        let (lat, lon, place) = {
            let cfg = self.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
            (cfg.weather.lat, cfg.weather.lon, cfg.weather.place.clone())
        };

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
            "alert_kind": "推算",
            "source": "Open-Meteo（预警按气温/降水/风速推算）",
        }))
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
}
