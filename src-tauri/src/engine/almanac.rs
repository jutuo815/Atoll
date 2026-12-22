// 离线农历与二十四节气（零外部接口）
//
// 农历：按天文朔望（Meeus 第 49 章新月算法）+ 无中气置闰规则推导，
//       不依赖年份查表，1900–2100 都可算。
// 节气：用通行的 1900 基准分钟表（与寿星万年历同源的线性回归），
//       在 1900–2100 内日期误差不超过一天（绝大多数年份完全一致）。
// 所有日期均为东八区（北京时间）民用日。

use serde_json::{json, Value};
use crate::engine::clock::{civil_from_days, days_from_civil};

const TERM_NAMES: [&str; 24] = [
    "小寒", "大寒", "立春", "雨水", "惊蛰", "春分", "清明", "谷雨", "立夏", "小满", "芒种", "夏至",
    "小暑", "大暑", "立秋", "处暑", "白露", "秋分", "寒露", "霜降", "立冬", "小雪", "大雪", "冬至",
];

// 各节气相对基准时刻的分钟偏移（小寒..冬至）
const TERM_MIN: [i64; 24] = [
    0, 21208, 42467, 63836, 85337, 107014, 128867, 150921, 173149, 195551, 218072, 240693, 263343,
    285989, 308563, 331033, 353350, 375494, 397447, 419210, 440795, 462224, 483532, 504758,
];

const LUNAR_MONTH: [&str; 12] = [
    "正月", "二月", "三月", "四月", "五月", "六月", "七月", "八月", "九月", "十月", "冬月", "腊月",
];
const LUNAR_DAY: [&str; 30] = [
    "初一", "初二", "初三", "初四", "初五", "初六", "初七", "初八", "初九", "初十", "十一", "十二",
    "十三", "十四", "十五", "十六", "十七", "十八", "十九", "二十", "廿一", "廿二", "廿三", "廿四",
    "廿五", "廿六", "廿七", "廿八", "廿九", "三十",
];
const ZODIAC: [&str; 12] = [
    "鼠", "牛", "虎", "兔", "龙", "蛇", "马", "羊", "猴", "鸡", "狗", "猪",
];

fn sin_deg(x: f64) -> f64 {
    x.to_radians().sin()
}

/// 太阳视黄经（度，0..360）—— Meeus 低精度公式，误差约 0.005°（≈7 分钟）
fn sun_lon(jde: f64) -> f64 {
    let t = (jde - 2451545.0) / 36525.0;
    let l0 = 280.46646 + 36000.76983 * t + 0.0003032 * t * t;
    let m = 357.52911 + 35999.05029 * t - 0.0001537 * t * t;
    let c = (1.914602 - 0.004817 * t - 0.000014 * t * t) * sin_deg(m)
        + (0.019993 - 0.000101 * t) * sin_deg(2.0 * m)
        + 0.000289 * sin_deg(3.0 * m);
    let omega = 125.04 - 1934.136 * t;
    (l0 + c - 0.00569 - 0.00478 * sin_deg(omega)).rem_euclid(360.0)
}

/// 某个公历年的第 idx 个节气（0=小寒 … 23=冬至）落在东八区的民用日（1970 起的天数）
pub fn term_day(year: i64, idx: usize) -> i64 {
    let base_ms = days_from_civil(1900, 1, 6) as f64 * 86_400_000.0
        + (2.0 * 3600.0 + 5.0 * 60.0) * 1000.0;
    let est_ms = base_ms
        + 31_556_925_974.7 * (year as f64 - 1900.0)
        + TERM_MIN[idx % 24] as f64 * 60_000.0;
    let target = (285.0 + idx as f64 * 15.0).rem_euclid(360.0);
    let mut jde = est_ms / 86_400_000.0 + 2_440_587.5 + delta_t(year as f64) / 86_400.0;
    // 牛顿迭代：太阳每天走约 0.9856°
    for _ in 0..8 {
        let mut d = target - sun_lon(jde);
        while d > 180.0 {
            d -= 360.0;
        }
        while d < -180.0 {
            d += 360.0;
        }
        jde += d / 0.98564736;
        if d.abs() < 1e-7 {
            break;
        }
    }
    let jd_utc = jde - delta_t(year as f64) / 86_400.0;
    let ms = (jd_utc - 2_440_587.5) * 86_400_000.0;
    ((ms + 8.0 * 3_600_000.0) / 86_400_000.0).floor() as i64
}

/// ΔT（TT−UT，秒），2005–2050 近似式，误差 < 1 秒
fn delta_t(year: f64) -> f64 {
    let t = year - 2000.0;
    62.92 + 0.32217 * t + 0.005589 * t * t
}

/// 第 k 个朔（k=0 为 2000-01-06）落在东八区的民用日
fn new_moon_day(k: f64) -> i64 {
    let t = k / 1236.85;
    let t2 = t * t;
    let t3 = t2 * t;
    let t4 = t3 * t;
    let mut jde = 2451550.09766 + 29.530588861 * k + 0.00015437 * t2 - 0.000000150 * t3
        + 0.00000000073 * t4;
    let e = 1.0 - 0.002516 * t - 0.0000074 * t2;
    let m = 2.5534 + 29.10535670 * k - 0.0000014 * t2 - 0.00000011 * t3;
    let mp = 201.5643 + 385.81693528 * k + 0.0107582 * t2 + 0.00001238 * t3 - 0.000000058 * t4;
    let f = 160.7108 + 390.67050284 * k - 0.0016118 * t2 - 0.00000227 * t3 + 0.000000011 * t4;
    let om = 124.7746 - 1.56375588 * k + 0.0020672 * t2 + 0.00000215 * t3;
    jde += -0.40720 * sin_deg(mp)
        + 0.17241 * e * sin_deg(m)
        + 0.01608 * sin_deg(2.0 * mp)
        + 0.01039 * sin_deg(2.0 * f)
        + 0.00739 * e * sin_deg(mp - m)
        - 0.00514 * e * sin_deg(mp + m)
        + 0.00208 * e * e * sin_deg(2.0 * m)
        - 0.00111 * sin_deg(mp - 2.0 * f)
        - 0.00057 * sin_deg(mp + 2.0 * f)
        + 0.00056 * e * sin_deg(2.0 * mp + m)
        - 0.00042 * sin_deg(3.0 * mp)
        + 0.00042 * e * sin_deg(m + 2.0 * f)
        + 0.00038 * e * sin_deg(m - 2.0 * f)
        - 0.00024 * e * sin_deg(2.0 * mp - m)
        - 0.00017 * sin_deg(om)
        - 0.00007 * sin_deg(mp + 2.0 * m)
        + 0.00004 * sin_deg(2.0 * mp - 2.0 * f)
        + 0.00004 * sin_deg(3.0 * m)
        + 0.00003 * sin_deg(mp + m - 2.0 * f)
        + 0.00003 * sin_deg(2.0 * mp + 2.0 * f)
        - 0.00003 * sin_deg(mp + m + 2.0 * f)
        + 0.00003 * sin_deg(mp - m + 2.0 * f)
        - 0.00002 * sin_deg(mp - m - 2.0 * f)
        - 0.00002 * sin_deg(3.0 * mp + m)
        + 0.00002 * sin_deg(4.0 * mp);
    // JDE(力学时) → UT：年 ≈ 2000 + k/12.3685
    let year = 2000.0 + k / 12.3685;
    let jd_utc = jde - delta_t(year) / 86_400.0;
    let ms = (jd_utc - 2_440_587.5) * 86_400_000.0;
    ((ms + 8.0 * 3_600_000.0) / 86_400_000.0).floor() as i64
}

/// 含冬至的那个农历月（十一月）的朔序号 k
fn month11_k(ws_year: i64) -> f64 {
    let ws = term_day(ws_year, 23);
    // k=0 的朔日约为 10962（1970 起天数）
    let est = (ws as f64 - 10962.2) / 29.530588861;
    let base = est.floor() as i64;
    let mut best = base as f64;
    for d in -3..=4 {
        let k = (base + d) as f64;
        if new_moon_day(k) <= ws {
            best = k;
        }
    }
    best
}

fn zhongqi_days(y0: i64, y1: i64) -> Vec<i64> {
    let mut v = Vec::new();
    for y in y0..=y1 {
        for idx in (1..24).step_by(2) {
            v.push(term_day(y, idx));
        }
    }
    v
}

pub struct LunarDate {
    pub year: i64,
    pub month: u8,
    pub day: u8,
    pub leap: bool,
    pub month_name: String,
    pub day_name: String,
    pub zodiac: String,
}

/// 公历 → 农历
pub fn lunar_of(y: i64, m: i64, d: i64) -> LunarDate {
    let target = days_from_civil(y, m, d);
    let k0 = month11_k(y - 1);
    let k1 = month11_k(y);
    let n = (k1 - k0).round() as i64;
    let mut starts: Vec<i64> = Vec::new();
    for i in 0..=n {
        starts.push(new_moon_day(k0 + i as f64));
    }
    let mut leap_idx: Option<i64> = None;
    if n == 13 {
        let zq = zhongqi_days(y - 1, y + 1);
        for i in 1..n {
            let s = starts[i as usize];
            let e = starts[(i + 1) as usize] - 1;
            if !zq.iter().any(|&z| z >= s && z <= e) {
                leap_idx = Some(i);
                break;
            }
        }
    }
    let mut ly = y - 1;
    let mut num: i64 = 11;
    for i in 0..n {
        let s = starts[i as usize];
        let e = starts[(i + 1) as usize] - 1;
        let mut leap = false;
        if i > 0 {
            if leap_idx == Some(i) {
                leap = true;
            } else {
                num = (num % 12) + 1;
                if num == 1 {
                    ly += 1;
                }
            }
        }
        if target >= s && target <= e {
            let day = (target - s + 1).clamp(1, 30) as usize;
            let zidx = (ly - 4).rem_euclid(12) as usize;
            return LunarDate {
                year: ly,
                month: num as u8,
                day: day as u8,
                leap,
                month_name: format!(
                    "{}{}",
                    if leap { "闰" } else { "" },
                    LUNAR_MONTH[(num - 1) as usize]
                ),
                day_name: LUNAR_DAY[day - 1].to_string(),
                zodiac: ZODIAC[zidx].to_string(),
            };
        }
    }
    // 理论上走不到；兜底给出公历日期
    LunarDate {
        year: y,
        month: m as u8,
        day: d as u8,
        leap: false,
        month_name: format!("{m}月"),
        day_name: format!("{d}日"),
        zodiac: "".into(),
    }
}


/// 今天（公历 y-m-d）的农历 + 节气信息
pub fn day_info(y: i64, m: i64, d: i64) -> Value {
    let today = days_from_civil(y, m, d);
    let ld = lunar_of(y, m, d);

    // 今天的节气（若有）
    let mut today_term = String::new();
    for (idx, name) in TERM_NAMES.iter().enumerate() {
        if term_day(y, idx) == today {
            today_term = name.to_string();
            break;
        }
    }
    // 下一个节气
    let mut next_name = String::new();
    let mut next_day = 0i64;
    'outer: for yy in y..=y + 1 {
        for (idx, name) in TERM_NAMES.iter().enumerate() {
            let td = term_day(yy, idx);
            if td > today {
                next_name = name.to_string();
                next_day = td;
                break 'outer;
            }
        }
    }
    let (_, nm, nd) = if next_day != 0 {
        civil_from_days(next_day)
    } else {
        (0, 0, 0)
    };
    let lunar = json!({
        "year": ld.year,
        "month": ld.month,
        "day": ld.day,
        "leap": ld.leap,
        "month_name": ld.month_name,
        "day_name": ld.day_name,
        "zodiac": ld.zodiac,
        "text": format!("农历{}{}", ld.month_name, ld.day_name),
    });
    let terms = json!({
        "today": today_term,
        "next": next_name,
        "next_date": if next_day != 0 { format!("{nm}/{nd}") } else { String::new() },
        "next_days": if next_day != 0 { next_day - today } else { 0 },
    });
    json!({ "lunar": lunar, "solar_terms": terms })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lunar_new_year_known_dates() {
        // 2026 春节 = 2026-02-17（正月初一）
        let a = lunar_of(2026, 2, 17);
        assert_eq!((a.month, a.day, a.leap), (1, 1, false), "2026-02-17 应正月初一");
        assert!(!a.month_name.contains("闰"));
        // 2025 春节 = 2025-01-29
        let b = lunar_of(2025, 1, 29);
        assert_eq!((b.month, b.day), (1, 1));
        // 2026 除夕 = 2026-02-16 腊月廿九（该年腊月只有 29 天）
        let c = lunar_of(2026, 2, 16);
        assert_eq!(c.month, 12);
        assert!(c.day == 29 || c.day == 30);
    }

    #[test]
    fn lunar_leap_month_2023() {
        // 2023 闰二月从 3 月 22 日开始
        let a = lunar_of(2023, 3, 22);
        assert_eq!(a.month, 2);
        assert!(a.leap, "2023-03-22 应为闰二月初一，实际 {}-{}", a.month, a.day);
    }

    #[test]
    fn solar_terms_dates_2026() {
        assert_eq!(term_day(2026, 2), days_from_civil(2026, 2, 4), "2026 立春 2/4");
        assert_eq!(term_day(2026, 5), days_from_civil(2026, 3, 20), "2026 春分 3/20");
    }

    #[test]
    fn day_info_has_lunar_and_next_term() {
        let v = day_info(2026, 12, 22);
        assert!(v["lunar"]["text"].as_str().unwrap().contains("农历"));
        assert!(!v["solar_terms"]["next"].as_str().unwrap().is_empty());
    }
}