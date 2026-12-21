// 万年历：公历网格 + 法定节假日 / 调休（holiday-cn 年度 JSON）。
//
// 数据源：https://raw.githubusercontent.com/NateScarlet/holiday-cn/master/<年>.json
//   { "year": 2026, "days": [ { "name":"春节", "date":"2026-02-15", "isOffDay":true }, ... ] }
// 一条一天：isOffDay=true 是放假，false 是调休补班（周末要上班）。
//
// 取数策略：先联网；失败退 `%APPDATA%\atoll\holiday\<年>.json` 的缓存；
// 缓存也没有就诚实报 null，面板写清原因，不拿估算值冒充。
//
// 农历 / 节气仍要年度数据源（§9.4），继续给 null。

use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Duration;

use crate::engine::clock::{self, days_from_civil};
use crate::engine::module::{Cost, Module};

const WEEKDAYS: [&str; 7] = ["一", "二", "三", "四", "五", "六", "日"];
const SRC: &str = "holiday-cn";
const URL: &str = "https://raw.githubusercontent.com/NateScarlet/holiday-cn/master";

struct Calendar;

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

fn cache_path(year: u16) -> PathBuf {
    cache_dir().join(format!("{year}.json"))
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

fn from_net(year: u16) -> Result<Vec<Day>, String> {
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
    // 写缓存，下次断网也能用
    if std::fs::create_dir_all(cache_dir()).is_ok() {
        let _ = std::fs::write(cache_path(year), &body);
    }
    Ok(days)
}

fn from_cache(year: u16) -> Option<Vec<Day>> {
    let text = std::fs::read_to_string(cache_path(year)).ok()?;
    parse_days(&text)
}

/// 某一年：联网优先，失败退缓存
fn load_year(year: u16) -> (Option<Vec<Day>>, &'static str) {
    match from_net(year) {
        Ok(d) => (Some(d), "net"),
        Err(_) => match from_cache(year) {
            Some(d) => (Some(d), "cache"),
            None => (None, "none"),
        },
    }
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
    // 1970-01-01 是周四：epoch % 7 == 0 → 周四（周一算 0 时是 3）
    let idx = ((epoch % 7 + 7) % 7 + 3) % 7;
    format!("周{}", WEEKDAYS[idx as usize])
}

impl Module for Calendar {
    fn id(&self) -> &'static str {
        "calendar"
    }
    fn title(&self) -> &'static str {
        "万年历"
    }
    fn interval(&self) -> Duration {
        // 假期表一年才变；网断了每分钟重试也没意义，一小时一次足够
        Duration::from_secs(3600)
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

        // 只取用得上的年份：今年必取；12 月还要看明年（跨年的假期会显示在网格里）
        let mut years = vec![t.year];
        if t.month == 12 {
            years.push(t.year + 1);
        }
        let mut days: Vec<Day> = Vec::new();
        let mut state = "none";
        let mut got_years: Vec<u16> = Vec::new();
        for y in years {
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

        // 网格：周一开头，1 号前的格子补齐，凑满整周
        let month_days = t.days_in_month();
        let lead = (((t.weekday_mon0() as i64 - (t.day as i64 - 1)) % 7) + 7) % 7;
        let first = today - (t.day as i64 - 1) - lead;
        let mut total = lead + month_days as i64;
        if total % 7 != 0 {
            total += 7 - total % 7;
        }
        let mut cells = Vec::with_capacity(total as usize);
        let mut month_rest = 0;
        let mut month_work = 0;
        for k in 0..total {
            let epoch = first + k;
            let (_, m, d) = clock::civil_from_days(epoch);
            let out = m != t.month as i64;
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
                "n": d,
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
            "法定节假日没取到（离线且没有缓存），网格只标公历｜农历/节气仍未接".to_string()
        } else {
            let how = match state {
                "net" => "联网更新",
                "cache" => "本地缓存",
                _ => "未知",
            };
            format!(
                "节假日：{SRC} {}（{how}）｜农历·节气未接",
                got_years
                    .iter()
                    .map(|y| y.to_string())
                    .collect::<Vec<_>>()
                    .join("/")
            )
        };

        Ok(json!({
            "year": t.year,
            "month": t.month,
            "today": t.day,
            "weekday": t.weekday_mon0(),
            "weekday_text": WEEKDAYS[t.weekday_mon0() as usize],
            "month_days": month_days,
            "cells": cells,
            "month_rest": month_rest,
            "month_work": month_work,
            "holiday": holiday,
            "next_work": next_work,
            "source": SRC,
            "state": state,
            "lunar": Value::Null,
            "solar_terms": Value::Null,
            "note": note,
        }))
    }
}

pub fn module() -> Box<dyn Module> {
    Box::new(Calendar)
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
        assert_eq!(wd_text(days_from_civil(2026, 2, 14)), "周六");
    }
}
