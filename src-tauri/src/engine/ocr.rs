// 屏幕文字识别：Windows 自带 Windows.Media.Ocr（免费、离线、中文可用）。
//
// 只在用户点「提取文字 / 翻译」或存图后后台跑一次；识别失败就把原因原样带回去，
// 不假装认出来了。调用方负责在后台线程里调（IAsyncOperation::get 会阻塞等结果）。

/// 缺语言包时返回给前端的可操作指引（OCR = 可选能力，提示要告诉用户怎么装）
pub const MISSING_LANG_PACK: &str = "本机缺 OCR 语言包：打开 Windows 设置 → 时间和语言 → 语言和区域 → 中文(简体) → 语言选项 → 安装「光学字符识别」，装完重启 Atoll 即可识别中文；英文可从「English (United States)」添加同一项";

/// WinRT 初始化 RAII 守卫：RoInitialize 成功（S_OK / S_FALSE）时，离开作用域配对 RoUninitialize。
#[cfg(windows)]
struct RoInitGuard(bool);

#[cfg(windows)]
impl Drop for RoInitGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                windows::Win32::System::WinRT::RoUninitialize();
            }
        }
    }
}

/// 对一张本地图片（PNG / JPG 等 BitmapDecoder 认得的格式）做 OCR，返回按行拼好的文字。
#[cfg(windows)]
pub fn recognize_file(path: &std::path::Path) -> Result<String, String> {
    use windows::core::HSTRING;
    use windows::Graphics::Imaging::BitmapDecoder;
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::FileAccessMode;
    use windows::Storage::StorageFile;
    use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

    if !path.is_file() {
        return Err("图片文件不在了".into());
    }
    // 已经初始化过（别的线程类型）时这里会返回错误，忽略即可；
    // 成功的初始化必须配对一次 RoUninitialize，交给守卫在所有分支退出时释放。
    let ro_ok = unsafe { RoInitialize(RO_INIT_MULTITHREADED).is_ok() };
    let _ro = RoInitGuard(ro_ok);

    let p = path.display().to_string();
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(p.as_str()))
        .map_err(|e| format!("打开图片失败：{e}"))?
        .get()
        .map_err(|e| format!("打开图片失败：{e}"))?;
    let stream = file
        .OpenAsync(FileAccessMode::Read)
        .map_err(|e| format!("读图片失败：{e}"))?
        .get()
        .map_err(|e| format!("读图片失败：{e}"))?;
    let decoder = BitmapDecoder::CreateAsync(&stream)
        .map_err(|e| format!("解码图片失败：{e}"))?
        .get()
        .map_err(|e| format!("解码图片失败：{e}"))?;
    let bitmap = decoder
        .GetSoftwareBitmapAsync()
        .map_err(|e| format!("取位图失败：{e}"))?
        .get()
        .map_err(|e| format!("取位图失败：{e}"))?;

    // 按配置的 OCR 语言偏好优先创建识别引擎，失败后回退用户 Profile 语言与中/英候选
    let pref = crate::host::config_snapshot()
        .map(|c| c.clip.ocr_lang)
        .unwrap_or_else(|| "zh-en".into());
    let engine = match pref.as_str() {
        "ja" => try_create_engine_for(&["ja-JP", "ja"])
            .or_else(|| OcrEngine::TryCreateFromUserProfileLanguages().ok())
            .or_else(|| try_create_engine_for(&["zh-Hans-CN", "zh-Hans", "en-US"])),
        "en" => try_create_engine_for(&["en-US", "en-GB"])
            .or_else(|| OcrEngine::TryCreateFromUserProfileLanguages().ok())
            .or_else(|| try_create_engine_for(&["zh-Hans-CN", "zh-Hans"])),
        _ => OcrEngine::TryCreateFromUserProfileLanguages()
            .ok()
            .or_else(|| try_create_engine_for(&["zh-Hans-CN", "zh-Hans", "en-US"])),
    }
    .ok_or_else(|| crate::engine::ocr::MISSING_LANG_PACK.to_string())?;

    let result = engine
        .RecognizeAsync(&bitmap)
        .map_err(|e| format!("识别失败：{e}"))?
        .get()
        .map_err(|e| format!("识别失败：{e}"))?;

    let mut lines: Vec<String> = Vec::new();
    if let Ok(list) = result.Lines() {
        let n = list.Size().unwrap_or(0);
        for i in 0..n {
            if let Ok(line) = list.GetAt(i) {
                if let Ok(t) = line.Text() {
                    let s = t.to_string();
                    if !s.trim().is_empty() {
                        lines.push(s);
                    }
                }
            }
        }
    }
    if lines.is_empty() {
        if let Ok(t) = result.Text() {
            let s = t.to_string();
            if !s.trim().is_empty() {
                lines.push(s);
            }
        }
    }
    if lines.is_empty() {
        return Err("图里没有认出文字".into());
    }
    let tidy: Vec<String> = lines.iter().map(|l| tidy_spaces(l)).filter(|l| !l.trim().is_empty()).collect();
    if tidy.is_empty() {
        return Err("图里没有认出文字".into());
    }
    Ok(tidy.join("\n"))
}

#[cfg(windows)]
fn try_create_engine_for(tags: &[&str]) -> Option<windows::Media::Ocr::OcrEngine> {
    use windows::core::HSTRING;
    use windows::Media::Ocr::OcrEngine;
    for tag in tags {
        if let Ok(lang) = windows::Globalization::Language::CreateLanguage(&HSTRING::from(*tag)) {
            if let Ok(e) = OcrEngine::TryCreateFromLanguage(&lang) {
                return Some(e);
            }
        }
    }
    None
}

/// 汉字 / 中文标点（Windows OCR 常在中文逐字之间塞空格）
fn is_cjk_like(c: char) -> bool {
    matches!(
        c as u32,
        0x3000..=0x303F          // 中文标点
            | 0x3400..=0x4DBF    // 扩展 A
            | 0x4E00..=0x9FFF    // 基本汉字
            | 0xF900..=0xFAFF    // 兼容汉字
            | 0xFF00..=0xFFEF    // 全角标点
            | 0x20000..=0x2EBEF  // 扩展 B–F
            | 0x30000..=0x3134F  // 扩展 G
    )
}

/// 去掉中文相邻字符之间的空格（"会 议 纪 要" → "会议纪要"），英文单词之间的空格保留
pub fn tidy_spaces(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    for (i, &c) in chars.iter().enumerate() {
        if c == ' ' || c == '\u{3000}' {
            let prev = i.checked_sub(1).and_then(|j| chars.get(j)).copied();
            let next = chars.get(i + 1).copied();
            if let (Some(p), Some(n)) = (prev, next) {
                if is_cjk_like(p) && is_cjk_like(n) {
                    continue;
                }
            }
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tidy_cjk_spaces_keeps_english_words() {
        assert_eq!(tidy_spaces("会 议 纪 要 测 试"), "会议纪要测试");
        assert_eq!(tidy_spaces("Hello Atoll 2026"), "Hello Atoll 2026");
        assert_eq!(tidy_spaces("Hello 会 议 Atoll"), "Hello 会议 Atoll");
        assert_eq!(tidy_spaces("一 二 ， 三"), "一二，三");
    }
}

#[cfg(not(windows))]
pub fn recognize_file(_path: &std::path::Path) -> Result<String, String> {
    Err("这个平台还没接 OCR".into())
}