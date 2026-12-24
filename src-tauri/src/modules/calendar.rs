// 万年历：公历网格 + 法定节假日 / 调休（holiday-cn 年度 JSON）。
//
// 数据源：https://raw.githubusercontent.com/NateScarlet/holiday-cn/master/<年>.json
//   { "year": 2026, "days": [ { "name":"春节", "date":"2026-02-15", "isOffDay":true }, ... ] }
// 一条一天：isOffDay=true 是放假，false 是调休补班（周末要上班）。
//
// 取数策略（P1-6）：**先看本地缓存**。
//   · 缓存文件 7 天内有效 → 直接用，不联网（避免每次启动等 6s 网络）；
//   · 缓存过期或缺失 → 联网拉取并写缓存；失败退回过期缓存；
//   · 都没有就诚实报 null，面板写清原因，不拿估算值冒充。
//
// 跨零点：interval 设为「到下一个本地零点 + 5 秒」，零点后重算今日高亮。
// 翻月：面板上的 ‹ › 调 calendar_shift(delta)，「今天」调 calendar_reset()。
//
// 农历 / 节气仍要年度数据源（§9.4），继续给 null。

use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use crate::engine::clock::{self, days_from_civil, LocalTime};
use crate::engine::module::{Cost, Module};

const WEEKDAYS: [&str; 7] = ["一", "二", "三", "四", "五", "六", "日"];
const SRC: &str = "holiday-cn";
const URL: &str = "https://raw.githubusercontent.com/NateScarlet/holiday-cn/master";
/// 缓存有效期：节假日表一年才变，7 天内不重复联网
const CACHE_TTL_SECS: u64 = 7 * 86_400;

/// 面板当前查看的月份相对今天的偏移（0 = 本月）
static CAL_OFFSET: AtomicI32 = AtomicI32::new(0);

struct Calendar {
    /// 下一轮间隔（毫秒），每轮 fetch 末尾按「距下一个零点」更新
    next_ms: AtomicU64,
    cfg: crate::modules::CfgHandle,
}

/// 翻月（delta = ±1），夹在 ±24 个月内
pub fn shift(delta: i32) {
    let cur = CAL_OFFSET.load(Ordering::SeqCst);
    CAL_OFFSET.store((cur + delta).clamp(-24, 24), Ordering::SeqCst);
}

/// 回到今天（本月）
pub fn reset() {
    CAL_OFFSET.store(0, Ordering::SeqCst);
}

/// 一天假期数据
#[derive(Clone, Debug)]
struct Day {
    name: String,
    off: bool,
    epoch: i64,
}

/// 一段连续假期（holiday-cn 每天一条，同名的连续 off=true 归成一段）
#[derive(Clone, Debug)]
struct Span {
    name: String,
    start: i64,
    end: i64,
}

impl Span {
    fn len(&self) -> i64 {
        self.end - self.start + 1
    }
}

fn cache_dir() -> PathBuf {
    crate::engine::paths::holiday_dir()
}

fn parse_date(s: &str) -> Option<i64> {
    let mut it = s.split('-');
    let y: i64 = it.next()?.trim().parse().ok()?;
    let m: i64 = it.next()?.trim().parse().ok()?;
    let d: i64 = it.next()?.trim().parse().ok()?;
    Some(days_from_civil(y, m, d))
}

fn parse_days(text: &str) -> Option<Vec<Day>> {
    let v: Value = serde_json::from_str(text).ok()?;
    let arr = v.get("days")?.as_array()?;
    let mut out = Vec::with_capacity(arr.len());
    for d in arr {
        let date = d.get("date")?.as_str()?.to_string();
        let name = d.get("name")?.as_str()?.to_string();
        let off = d.get("isOffDay")?.as_bool()?;
        let epoch = parse_date(&date)?;
        out.push(Day { name, off, epoch });
    }
    out.sort_by_key(|d| d.epoch);
    Some(out)
}

/// 联网拿一年的原始响应体
fn from_net(year: u16) -> Result<(Vec<Day>, String), String> {
    let url = format!("{URL}/{year}.json");
    let body = ureq::AgentBuilder::new()
        .timeout(Duration::from_millis(6000))
        .build()
        .get(&url)
        .call()
        .map_err(|e| format!("请求失败：{e}"))?
        .into_string()
        .map_err(|e| format!("读取响应失败：{e}"))?;
    let days = parse_days(&body).ok_or_else(|| "响应不是假期表格式".to_string())?;
    Ok((days, body))
}

fn cache_age(path: &Path, now: SystemTime) -> Option<u64> {
    let m = std::fs::metadata(path).ok()?;
    let modified = m.modified().ok()?;
    now.duration_since(modified).ok().map(|d| d.as_secs())
}

/// 缓存优先的一年之数据。抽出来便于测试：传入目录、当前时间和假网络。
fn load_year_in(
    dir: &Path,
    year: u16,
    now: SystemTime,
    net: impl FnOnce() -> Result<(Vec<Day>, String), String>,
) -> (Option<Vec<Day>>, &'static str) {
    let path = dir.join(format!("{year}.json"));
    let cached = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| parse_days(&t));
    if let (Some(days), Some(age)) = (&cached, cache_age(&path, now)) {
        if age <= CACHE_TTL_SECS {
            return (Some(days.clone()), "cache"); // 缓存还新鲜：不联网
        }
    }
    match net() {
        Ok((days, body)) => {
            if std::fs::create_dir_all(dir).is_ok() {
                let _ = std::fs::write(&path, &body);
            }
            (Some(days), "net")
        }
        Err(_) => match cached {
            Some(d) => (Some(d), "cache"),
            None => (None, "none"),
        },
    }
}

fn load_year(year: u16) -> (Option<Vec<Day>>, &'static str) {
    load_year_in(&cache_dir(), year, SystemTime::now(), || from_net(year))
}

/// 连续 off=true 且同名的日子归成一段
fn spans(days: &[Day]) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    for d in days.iter().filter(|d| d.off) {
        match out.last_mut() {
            Some(last) if last.name == d.name && last.end + 1 == d.epoch => last.end = d.epoch,
            _ => out.push(Span {
                name: d.name.clone(),
                start: d.epoch,
                end: d.epoch,
            }),
        }
    }
    out
}

fn md(epoch: i64) -> String {
    let (_, m, d) = clock::civil_from_days(epoch);
    format!("{m}/{d}")
}

/// 周几（周一起算）用来在文案里带上「周六」
fn wd_text(epoch: i64) -> String {
    let idx = (epoch + 3).rem_euclid(7) as usize;
    format!("周{}", WEEKDAYS[idx])
}

fn weekday_mon0(epoch: i64) -> u32 {
    ((epoch + 3).rem_euclid(7)) as u32
}

fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn days_in_month(y: i64, m: i64) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(y) => 29,
        2 => 28,
        _ => 30,
    }
}

/// 到下一个本地零点还有多少秒（+5 秒余量，保证零点已经过去）
fn secs_to_next_midnight(t: &LocalTime) -> u64 {
    let passed = t.hour as u64 * 3600 + t.minute as u64 * 60 + t.second as u64;
    (86_400 - passed).max(1) + 5
}

impl Module for Calendar {
    fn id(&self) -> &'static str {
        "calendar"
    }
    fn title(&self) -> &'static str {
        "万年历"
    }
    fn interval(&self) -> Duration {
        // fetch 末尾会按「距下一个本地零点」更新；还没跑过时先给一小时兜底
        let ms = self.next_ms.load(Ordering::SeqCst);
        if ms == 0 {
            Duration::from_secs(3600)
        } else {
            Duration::from_millis(ms)
        }
    }
    fn cost(&self) -> Cost {
        Cost::THREAD
    }
    /// 走网络，默认 800ms 不够
    fn budget(&self) -> Duration {
        Duration::from_millis(7000)
    }

    fn fetch(&self) -> Result<Value, String> {
        let t = clock::now();
        let today = days_from_civil(t.year as i64, t.month as i64, t.day as i64);

        let cal = {
            let c = self.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
            c.calendar.clone()
        };
        let sun_first = cal.week_start.eq_ignore_ascii_case("sun");
        // 周标题顺序：周一开头（默认）或周日开头
        let headers: Vec<String> = if sun_first {
            ["日", "一", "二", "三", "四", "五", "六"]
                .iter()
                .map(|s| s.to_string())
                .collect()
        } else {
            WEEKDAYS.iter().map(|s| s.to_string()).collect()
        };

        // 当前查看的月份 = 本月 + offset 个月
        let offset = CAL_OFFSET.load(Ordering::SeqCst);
        let total = (t.year as i32) * 12 + (t.month as i32 - 1) + offset;
        let vy = total.div_euclid(12) as i64;
        let vm = (total.rem_euclid(12) + 1) as i64;

        // 用得上的年份：本月/查看月所在年必取；任一是 12 月还要看明年（跨年假期会出现在网格里）
        let mut year_set: BTreeSet<u16> = BTreeSet::new();
        year_set.insert(t.year);
        year_set.insert(vy as u16);
        if t.month == 12 || vm == 12 {
            year_set.insert(t.year + 1);
        }
        let mut days: Vec<Day> = Vec::new();
        let mut state = "none";
        let mut got_years: Vec<u16> = Vec::new();
        for y in year_set {
            let (got, how) = load_year(y);
            if let Some(mut d) = got {
                got_years.push(y);
                days.append(&mut d);
                // net 优先：只要有一年是联网拿到的就算 net
                if how == "net" || state == "none" {
                    state = how;
                }
            }
        }
        days.sort_by_key(|d| d.epoch);

        // 日期 → (假名, 是否放假)
        let find = |epoch: i64| days.iter().find(|d| d.epoch == epoch).cloned();

        // 网格：默认周一开头；周日开头时前导空格偏移 +1（按周日起算的列序）
        let month_days = days_in_month(vy, vm);
        let first_day = days_from_civil(vy, vm, 1);
        let lead = if sun_first {
            ((weekday_mon0(first_day) + 1) % 7) as i64
        } else {
            weekday_mon0(first_day) as i64
        };
        let first = first_day - lead;
        let mut total_cells = lead + month_days as i64;
        if total_cells % 7 != 0 {
            total_cells += 7 - total_cells % 7;
        }
        let mut cells = Vec::with_capacity(total_cells as usize);
        let mut month_rest = 0;
        let mut month_work = 0;
        for k in 0..total_cells {
            let epoch = first + k;
            let (cy, cm, cd) = clock::civil_from_days(epoch);
            let out = cm != vm || cy != vy;
            let hit = find(epoch);
            let mark = match &hit {
                Some(x) if x.off => {
                    if !out {
                        month_rest += 1;
                    }
                    "休"
                }
                Some(_) => {
                    if !out {
                        month_work += 1;
                    }
                    "班"
                }
                None => "",
            };
            cells.push(json!({
                "n": cd,
                "out": out,
                "today": epoch == today,
                "mark": mark,
                "tag": hit.as_ref().map(|x| x.name.clone()).unwrap_or_default(),
            }));
        }

        // 下一个假期段：还没结束的第一段
        let sp = spans(&days);
        let next_span = sp.iter().find(|s| s.end >= today);
        let holiday = next_span.map(|s| {
            let start_in = s.start - today; // >0 还没开始，<=0 正在进行
            json!({
                "name": s.name,
                "date": md(s.start),
                "len": s.len(),
                "days": if start_in > 0 { start_in } else { 0 },
                "running": start_in <= 0,
                "until": md(s.end),
            })
        });

        // 下一个补班日（今天及以后）
        let next_work = days.iter().find(|d| !d.off && d.epoch >= today).map(|d| {
            json!({
                "name": d.name,
                "date": md(d.epoch),
                "weekday": wd_text(d.epoch),
                "days": d.epoch - today,
            })
        });

        let note = if days.is_empty() {
            "法定节假日没取到（离线且没有缓存），网格只标公历｜农历/节气：本机离线算法".to_string()
        } else {
            let how = match state {
                "net" => "联网更新",
                "cache" => "本地缓存",
                _ => "未知",
            };
            format!(
                "节假日：{SRC} {}（{how}）｜农历·节气：本机离线算法",
                got_years
                    .iter()
                    .map(|y| y.to_string())
                    .collect::<Vec<_>>()
                    .join("/")
            )
        };

        let almanac = crate::engine::almanac::day_info(t.year as i64, t.month as i64, t.day as i64);

        // 下一轮在下一个本地零点之后：跨零点自动重算今日高亮
        self.next_ms.store(
            secs_to_next_midnight(&t).saturating_mul(1000),
            Ordering::SeqCst,
        );

        Ok(json!({
            "year": vy,
            "month": vm,
            "today": t.day,
            "offset": offset,
            "weekday": t.weekday_mon0(),
            "weekday_text": WEEKDAYS[t.weekday_mon0() as usize],
            "weekdays": headers,
            "week_start": cal.week_start,
            "show_lunar": cal.show_lunar,
            "show_terms": cal.show_terms,
            "show_holidays": cal.show_holidays,
            "view": cal.view,
            "month_days": month_days,
            "cells": cells,
            "month_rest": month_rest,
            "month_work": month_work,
            "holiday": holiday,
            "next_work": next_work,
            "source": SRC,
            "state": state,
            "lunar": almanac["lunar"],
            "solar_terms": almanac["solar_terms"],
            "note": note,
        }))
    }
}

pub fn module(cfg: crate::modules::CfgHandle) -> Box<dyn Module> {
    Box::new(Calendar {
        next_ms: AtomicU64::new(0),
        cfg,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"year":2026,"days":[
        {"name":"元旦","date":"2026-01-01","isOffDay":true},
        {"name":"元旦","date":"2026-01-02","isOffDay":true},
        {"name":"元旦","date":"2026-01-03","isOffDay":true},
        {"name":"元旦","date":"2026-01-04","isOffDay":false},
        {"name":"春节","date":"2026-02-14","isOffDay":false},
        {"name":"春节","date":"2026-02-15","isOffDay":true},
        {"name":"春节","date":"2026-02-16","isOffDay":true}
    ]}"#;

    #[test]
    fn parse_keeps_order_and_flags() {
        let d = parse_days(SAMPLE).unwrap();
        assert_eq!(d.len(), 7);
        assert!(d[0].off);
        assert_eq!(d[0].name, "元旦");
        assert!(!d[3].off, "1/4 是调休补班");
    }

    #[test]
    fn spans_group_consecutive_off_days() {
        let d = parse_days(SAMPLE).unwrap();
        let s = spans(&d);
        assert_eq!(s.len(), 2, "元旦一段、春节一段，补班天不进段");
        assert_eq!(s[0].len(), 3);
        assert_eq!(s[1].name, "春节");
        assert_eq!(s[1].len(), 2);
    }

    #[test]
    fn date_helpers_agree() {
        let e = days_from_civil(2026, 12, 21);
        assert_eq!(md(e), "12/21");
        // 2026-12-21 是周一
        assert_eq!(wd_text(e), "周一");
        assert_eq!(weekday_mon0(e), 0);
        assert_eq!(wd_text(days_from_civil(2026, 2, 14)), "周六");
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(days_in_month(2028, 2), 29);
        assert_eq!(days_in_month(2026, 12), 31);
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("atoll-cal-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn fresh_cache_is_used_without_network() {
        let dir = temp_dir("fresh");
        let path = dir.join("2026.json");
        std::fs::write(&path, SAMPLE).unwrap();
        let (days, how) = load_year_in(&dir, 2026, SystemTime::now(), || {
            panic!("缓存新鲜时不该联网");
        });
        assert_eq!(how, "cache");
        assert_eq!(days.unwrap().len(), 7);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stale_cache_prefers_net_and_falls_back_to_cache() {
        let dir = temp_dir("stale");
        let path = dir.join("2026.json");
        std::fs::write(&path, SAMPLE).unwrap();
        // 把 mtime 拨回 30 天前
        let old = SystemTime::now() - Duration::from_secs(30 * 86_400);
        let f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        f.set_modified(old).unwrap();
        drop(f);

        // 过期后尝试联网：成功则用新数据
        let (days, how) = load_year_in(&dir, 2026, SystemTime::now(), || {
            Ok((parse_days(SAMPLE).unwrap(), SAMPLE.to_string()))
        });
        assert_eq!(how, "net");
        assert!(days.is_some());

        // 拨回过期再断网：退回旧缓存而不是没有
        let f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        f.set_modified(old).unwrap();
        drop(f);
        let (days, how) = load_year_in(&dir, 2026, SystemTime::now(), || Err("离线".into()));
        assert_eq!(how, "cache");
        assert!(days.is_some());

        // 没缓存又断网 → none
        let (days, how) = load_year_in(&dir, 2031, SystemTime::now(), || Err("离线".into()));
        assert_eq!(how, "none");
        assert!(days.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn midnight_interval_is_positive_and_bounded() {
        let t = LocalTime {
            year: 2026,
            month: 12,
            day: 22,
            weekday: 2,
            hour: 23,
            minute: 59,
            second: 58,
            millis: 0,
        };
        let s = secs_to_next_midnight(&t);
        assert!((7..=12).contains(&s), "23:59:58 之后约 2 秒到零点：{s}");
        let t2 = LocalTime {
            hour: 0,
            minute: 0,
            second: 0,
            ..t
        };
        assert_eq!(secs_to_next_midnight(&t2), 86_405);
    }
}