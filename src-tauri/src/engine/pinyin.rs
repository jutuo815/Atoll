// 拼音首字母：中文文件名打拼音也能搜到（「会议纪要.docx」→ h y j y .docx）
//
// 不引第三方词典：用系统自带的 GB2312 编码（代码页 936）拿到区位码，
// 再按 23 个声母的起始区位查表。只覆盖 GB2312 常用汉字（够文件名用了），
// 生僻字 / 非汉字不参与首字母匹配，不影响原名匹配。

use std::collections::HashMap;
use std::sync::Mutex;

/// 各声母在 GB2312 里的起始区位（(区-160)*100 + (位-160)），最后一个是终止值
const BOUNDS: [u16; 24] = [
    1601, 1637, 1833, 2078, 2274, 2302, 2433, 2594, 2787, 3106, 3212, 3472, 3635, 3722, 3730,
    3858, 4027, 4086, 4390, 4558, 4684, 4925, 5249, 5600,
];
/// 没有 i / u / v 开头的声母
const LETTERS: &[u8; 23] = b"ABCDEFGHJKLMNOPQRSTWXYZ";

/// 单个汉字 → 拼音首字母（小写）；不是 GB2312 常用汉字就返回 None
#[cfg(windows)]
fn char_initial(c: char) -> Option<char> {
    use windows::Win32::Globalization::WideCharToMultiByte;
    let mut buf = [0u8; 4];
    let mut w = [0u16; 1];
    let mut units = [0u16; 2];
    let enc = c.encode_utf16(&mut units);
    w[0] = enc[0];
    if enc.len() != 1 {
        return None;
    }
    let n = unsafe {
        WideCharToMultiByte(
            936,
            0,
            &w[..1],
            Some(&mut buf),
            windows::core::PCSTR::null(),
            None,
        )
    };
    if n != 2 {
        return None;
    }
    let b1 = buf[0] as i32;
    let b2 = buf[1] as i32;
    // 只认 GB2312 汉字区：区 16-87，位 1-94
    if !(0xB0..=0xF7).contains(&b1) || !(0xA1..=0xFE).contains(&b2) {
        return None;
    }
    let code = ((b1 - 0xA0) * 100 + (b2 - 0xA0)) as u16;
    let mut idx = 0usize;
    while idx + 1 < BOUNDS.len() && code >= BOUNDS[idx + 1] {
        idx += 1;
    }
    if idx >= 23 || code >= BOUNDS[23] {
        return None;
    }
    Some((LETTERS[idx] as char).to_ascii_lowercase())
}

#[cfg(not(windows))]
fn char_initial(_c: char) -> Option<char> {
    None
}

fn cached_initial(c: char) -> Option<char> {
    static CACHE: std::sync::OnceLock<Mutex<HashMap<char, Option<char>>>> =
        std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(map) = cache.lock() {
        if let Some(v) = map.get(&c) {
            return *v;
        }
    }
    let v = char_initial(c);
    if let Ok(mut map) = cache.lock() {
        map.insert(c, v);
    }
    v
}

/// 把一串名字转成「首字母串」：ASCII 字母数字原样保留（小写），汉字转声母首字母，
/// 标点 / 空格 / 其他符号跳过。
pub fn initials(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if c.is_ascii() {
            continue;
        } else if let Some(i) = cached_initial(c) {
            out.push(i);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_is_kept_lowercase() {
        assert_eq!(initials("My File-01.txt"), "myfile01txt");
    }

    #[cfg(windows)]
    #[test]
    fn common_chinese_initials() {
        assert_eq!(initials("中国"), "zg");
        assert_eq!(initials("北京"), "bj");
        assert_eq!(initials("安全"), "aq");
        assert_eq!(initials("会议纪要.docx"), "hyjydocx");
    }
}