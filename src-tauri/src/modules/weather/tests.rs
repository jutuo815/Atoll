use super::*;
use super::parse::*;
use super::qweather::*;
use base64::Engine as _;
use ed25519_dalek::{SigningKey, Verifier, VerifyingKey};
use crate::engine::config::QWeatherCfg;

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
        let tok = sign_jwt(&key, "TEST_KID_01", "Q123456789", "PROJECT123", now);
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
        assert_eq!(header["kid"], "TEST_KID_01");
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
