use super::parse::*;
use super::qweather::*;
use super::*;
/// 把本次刷新得到的条目按子接口 fetched_at 较新者合并进目标缓存：
/// 写回前与磁盘上并发刷新期间写入的新数据合并，互不覆盖其他子接口 / 其他城市。
fn merge_cache(base: &mut WeatherCacheFile, ours: &WeatherCacheFile) {
    for (k, our_loc) in &ours.locations {
        let fresh_loc = base.locations.entry(k.clone()).or_default();
        for (part, v) in &our_loc.data {
            let our_at = our_loc.fetched_at.get(part).copied().unwrap_or(0);
            let old_at = fresh_loc.fetched_at.get(part).copied().unwrap_or(0);
            if our_at >= old_at {
                fresh_loc.data.insert(part.clone(), v.clone());
                fresh_loc.fetched_at.insert(part.clone(), our_at);
            }
        }
    }
}

pub(crate) fn fetch_qweather(wx: &WxCfg) -> Result<Value, String> {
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
        // 写回前在锁内重新从盘上加载：并发刷新期间别的线程可能已写入新条目，
        // 按子接口 fetched_at 较新者合并，避免整份启动时的内存快照覆盖磁盘上的新数据。
        let mut fresh = load_cache_at(&cache_path);
        merge_cache(&mut fresh, &file);
        if file.aqi_endpoint != aqi_before {
            fresh.aqi_endpoint = file.aqi_endpoint.clone();
        }
        save_cache_at(&cache_path, &fresh);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_keeps_newer_disk_parts_and_preserves_other_locations() {
        let mut base = WeatherCacheFile::default();
        let mut loc_a = LocCache::default();
        loc_a.data.insert("now".into(), json!({"now": {"temp": "10"}}));
        loc_a.fetched_at.insert("now".into(), 1_000);
        base.locations.insert("a,0".into(), loc_a);
        let mut loc_b = LocCache::default();
        loc_b.data.insert("now".into(), json!({"now": {"temp": "20"}}));
        loc_b.fetched_at.insert("now".into(), 2_000);
        base.locations.insert("b,0".into(), loc_b);

        let mut ours = WeatherCacheFile::default();
        let mut loc_a2 = LocCache::default();
        loc_a2.data.insert("now".into(), json!({"now": {"temp": "11"}}));
        loc_a2.fetched_at.insert("now".into(), 3_000);
        loc_a2.data.insert("daily".into(), json!({"daily": []}));
        loc_a2.fetched_at.insert("daily".into(), 3_000);
        ours.locations.insert("a,0".into(), loc_a2);

        merge_cache(&mut base, &ours);
        // a 城市 now 被更新、daily 新增；b 城市保持不动
        assert_eq!(base.locations["a,0"].data["now"]["now"]["temp"], "11");
        assert!(base.locations["a,0"].data.contains_key("daily"));
        assert_eq!(base.locations["b,0"].data["now"]["now"]["temp"], "20");
    }

    #[test]
    fn merge_does_not_overwrite_newer_disk_part() {
        let mut base = WeatherCacheFile::default();
        let mut loc = LocCache::default();
        loc.data.insert("now".into(), json!({"now": {"temp": "20"}}));
        loc.fetched_at.insert("now".into(), 5_000);
        base.locations.insert("a,0".into(), loc);

        let mut ours = WeatherCacheFile::default();
        let mut loc2 = LocCache::default();
        loc2.data.insert("now".into(), json!({"now": {"temp": "11"}}));
        loc2.fetched_at.insert("now".into(), 1_000);
        ours.locations.insert("a,0".into(), loc2);

        merge_cache(&mut base, &ours);
        assert_eq!(base.locations["a,0"].data["now"]["now"]["temp"], "20");
    }
}
