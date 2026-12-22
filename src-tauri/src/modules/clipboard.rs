// 剪贴板中转站（模块 id 仍是 "tray"，跟长条配置里的名字对齐）
//
// 只读监听：每 2s 问一次 `GetClipboardSequenceNumber`，序号变了才真的打开剪贴板读一次。
// 读到的内容只放**内存**里（最多 8 条，进程退出就没了），不落盘 —— 剪贴板里常有密码、
// 验证码、客户资料，落盘就是把它们复制到磁盘上多存一份。
//
// 隐私开关按 Windows 自己的约定来：
//   · 带 `ExcludeClipboardContentFromMonitorProcessing` 格式 → 整条跳过
//   · `CanIncludeInClipboardHistory` 是 DWORD 且值为 0 → 整条跳过
// 密码管理器（1Password / Bitwarden / KeePass…）就是靠这两个标记告诉系统「别记我」。
//
// 点某一条 = 把它的文本重新放回剪贴板（覆盖当前内容，这是「中转站」的用处）。

use serde_json::{json, Value};
use std::sync::Mutex;
use std::time::Duration;

use crate::engine::clock;
use crate::engine::module::{Cost, Module};

const MAX_ITEMS: usize = 8;
/// 单条最多记这么多字符：再长就截断（复制回去也是截断后的版本）
const MAX_CHARS: usize = 64 * 1024;
const PREVIEW_CHARS: usize = 90;

/// 一次剪贴板嗅探的结果。
/// 必须区分「打开失败（Busy）」和「打开了但没有可记的内容（Skip）」：
/// 前者不能推进 last_seq，否则占着剪贴板的那一瞬间就漏掉一条。
enum Sniff {
    Item(Item),
    Skip,
    Busy,
}

#[derive(Clone, Debug)]
struct Item {
    seq: u32,
    kind: &'static str,
    preview: String,
    chars: usize,
    files: usize,
    at: i64,
}

pub struct Clipboard {
    state: Mutex<State>,
}

struct State {
    last_seq: u32,
    items: Vec<Item>,
}

impl Clipboard {
    fn new() -> Self {
        Self {
            state: Mutex::new(State {
                last_seq: 0,
                items: Vec::new(),
            }),
        }
    }
}

/// 取一条文本的前 N 个字符，换行压成空格
fn preview_of(s: &str) -> String {
    let flat: String = s
        .chars()
        .map(|c| {
            if c == '\n' || c == '\r' || c == '\t' {
                ' '
            } else {
                c
            }
        })
        .collect();
    let mut out: String = flat.trim().chars().take(PREVIEW_CHARS).collect();
    if flat.trim().chars().count() > PREVIEW_CHARS {
        out.push('…');
    }
    out
}

impl Module for Clipboard {
    fn id(&self) -> &'static str {
        "tray"
    }
    fn title(&self) -> &'static str {
        "剪贴板中转站"
    }
    fn interval(&self) -> Duration {
        // 2s 一次只看一个序号，代价约等于零；比这更密就没意义了（人手速跟不上）
        Duration::from_secs(2)
    }
    fn cost(&self) -> Cost {
        Cost::THREAD
    }

    fn fetch(&self) -> Result<Value, String> {
        let mut st = self
            .state
            .lock()
            .map_err(|_| "剪贴板状态锁坏了".to_string())?;
        let seq = sys::sequence();
        if seq != 0 && seq != st.last_seq {
            // 自己刚写回去的那一条不要再记一遍（否则点一次复制就多一条一模一样的）
            if sys::own_seq_is(seq) {
                st.last_seq = seq;
            } else {
                match sys::sniff(seq) {
                    Sniff::Item(item) => {
                        st.last_seq = seq;
                        st.items.insert(0, item);
                        st.items.truncate(MAX_ITEMS);
                    }
                    Sniff::Skip => st.last_seq = seq,
                    // 剪贴板正被别的程序占着：**不推进 last_seq**，下个 tick 再读，
                    // 否则这一次复制的内容就永远丢了
                    Sniff::Busy => {}
                }
            }
        }

        let items: Vec<Value> = st
            .items
            .iter()
            .map(|it| {
                json!({
                    "seq": it.seq,
                    "kind": it.kind,
                    "preview": it.preview,
                    "chars": it.chars,
                    "files": it.files,
                    "at": it.at,
                    "copyable": it.kind == "text",
                })
            })
            .collect();

        Ok(json!({
            "items": items,
            "count": items.len(),
            "watching": true,
            "note": if items.is_empty() {
                "还没抓到内容：复制点文字试试"
            } else {
                "只在本机内存里（最多 8 条，退出即清）· 带「别记我」标记的复制会跳过"
            },
            "source": "系统剪贴板（按序号轮询）",
        }))
    }
}

pub fn module() -> Box<dyn Module> {
    Box::new(Clipboard::new())
}

/// 把某一条文本放回剪贴板（面板里点一条就是调它）
pub fn copy_back(seq: u32) -> Result<String, String> {
    let text =
        sys::peek_item(seq).ok_or_else(|| "这条已经不在了（中转站只留最近 8 条）".to_string())?;
    sys::set_text(&text)?;
    Ok(format!("已复制回剪贴板（{} 字）", text.chars().count()))
}

/// 把一张图的 DIB 字节放进剪贴板（截图模块用）。
/// 走 sys 里同一套「自己写的要认出来」：放完记下新序号，
/// 否则截图会同时出现在中转站列表里，看起来像用户自己复制的。
pub fn set_dib(dib: &[u8]) -> Result<(), String> {
    sys::set_dib(dib)
}

/// 把一段文字放进剪贴板（截图「译」的结果直接可粘）。
/// 和 set_dib 一样会记下序号，不把它当中转站里的新一条。
pub fn set_text(text: &str) -> Result<usize, String> {
    sys::set_text(text)?;
    Ok(text.chars().count())
}

/// 当前剪贴板里的**文字**（搜索小窗的「搜剪贴板」用它）。
///
/// 只读一次、不记入中转站：这是"我现在想搜这段字"，不是"我复制过它"。
/// 空 / 没有文字 → 返回一句人话，别让前端自己去猜为什么没结果。
pub fn current_text() -> Result<String, String> {
    match sys::text_now() {
        Some(t) if !t.trim().is_empty() => Ok(t),
        _ => Err("剪贴板里没有文字（图片和文件搜不了）".into()),
    }
}

/// 中转站里存的文本副本：给 copy_back 用，什么都不读系统
static MIRROR: Mutex<Vec<(u32, String)>> = Mutex::new(Vec::new());

/// 我们自己写剪贴板时产生的序号：fetch 见到它就跳过，不要把自己写回去的内容再记一条。
///
/// 存**一串**而不是一个：只留最新一个的话，连着写两次（比如连点两次「译」）
/// 前一次的序号就被覆盖了，那一 tick 里它看起来像"用户自己复制的"，
/// 于是「营帐加建」这种本不该出现的东西会跑进中转站。
static OWN_SEQS: Mutex<Vec<u32>> = Mutex::new(Vec::new());
const OWN_SEQ_KEEP: usize = 16;

fn own_seq_set(seq: u32) {
    if seq == 0 {
        return;
    }
    if let Ok(mut v) = OWN_SEQS.lock() {
        v.retain(|s| *s != seq);
        v.push(seq);
        if v.len() > OWN_SEQ_KEEP {
            v.remove(0);
        }
    }
}

fn own_seq_is(seq: u32) -> bool {
    OWN_SEQS.lock().map(|v| v.contains(&seq)).unwrap_or(false)
}

fn mirror_put(seq: u32, text: &str) {
    if let Ok(mut m) = MIRROR.lock() {
        m.retain(|(s, _)| *s != seq);
        m.insert(0, (seq, text.to_string()));
        m.truncate(MAX_ITEMS);
    }
}

#[cfg(windows)]
mod sys {
    use super::*;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
        IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
    };
    use windows::Win32::UI::Shell::DragQueryFileW;

    /// CloseClipboard 的 RAII 守卫：任何提前 return 都不会把剪贴板一直占着
    struct ClipboardGuard;
    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }

    /// GlobalAlloc 的 RAII 守卫：写入失败 / 提前 return 时把内存还回去；
    /// SetClipboardData 成功后所有权交给系统，调用方 `.forget()` 解除守卫。
    struct MemGuard(Option<HGLOBAL>);
    impl MemGuard {
        fn forget(mut self) {
            self.0 = None;
        }
    }
    impl Drop for MemGuard {
        fn drop(&mut self) {
            if let Some(h) = self.0.take() {
                unsafe {
                    let _ = GlobalFree(h);
                }
            }
        }
    }

    /// 打开剪贴板：别的程序（输入法、密码管理器）可能正短暂占着，重试 3 次、每次隔 15ms。
    fn open_clipboard() -> Option<ClipboardGuard> {
        for i in 0..3 {
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Some(ClipboardGuard);
            }
            if i < 2 {
                std::thread::sleep(Duration::from_millis(15));
            }
        }
        None
    }

    // 剪贴板格式号：windows crate 0.58 没把它们放进 DataExchange，按 WinUser.h 的定值写死
    const CF_UNICODETEXT: u32 = 13;
    const CF_HDROP: u32 = 15;
    const CF_DIB: u32 = 8;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn reg(name: &str) -> u32 {
        let w = wide(name);
        unsafe { RegisterClipboardFormatW(PCWSTR(w.as_ptr())) }
    }

    pub fn sequence() -> u32 {
        unsafe { GetClipboardSequenceNumber() }
    }

    pub fn own_seq_is(seq: u32) -> bool {
        super::own_seq_is(seq)
    }

    /// 现在剪贴板里的纯文本（不改任何状态）
    pub fn text_now() -> Option<String> {
        with_clipboard(read_text).flatten()
    }

    /// 打开剪贴板 → 交给 f → 关闭。打开失败（别的程序正占着）返回 None。
    fn with_clipboard<T>(f: impl FnOnce() -> T) -> Option<T> {
        let _guard = open_clipboard()?;
        Some(f())
    }

    fn read_text() -> Option<String> {
        unsafe {
            if IsClipboardFormatAvailable(CF_UNICODETEXT).is_err() {
                return None;
            }
            let h = GetClipboardData(CF_UNICODETEXT).ok()?;
            let hg = HGLOBAL(h.0);
            // 不靠 NULL 终止符扫内存：用 GlobalSize 的实际上限截住，最多读 MAX_CHARS
            let cap = (GlobalSize(hg) / 2) as usize;
            if cap == 0 {
                return None;
            }
            let p = GlobalLock(hg) as *const u16;
            if p.is_null() {
                return None;
            }
            let mut n = 0usize;
            while n < cap && *p.add(n) != 0 {
                n += 1;
            }
            let take = n.min(MAX_CHARS * 2);
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, take));
            let _ = GlobalUnlock(hg);
            Some(s)
        }
    }

    fn read_files() -> Option<Vec<String>> {
        unsafe {
            if IsClipboardFormatAvailable(CF_HDROP).is_err() {
                return None;
            }
            let h = GetClipboardData(CF_HDROP).ok()?;
            let hdrop = windows::Win32::UI::Shell::HDROP(h.0);
            let n = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
            let mut out = Vec::new();
            for i in 0..n.min(8) {
                let mut buf = [0u16; 512];
                let len = DragQueryFileW(hdrop, i, Some(&mut buf));
                if len > 0 {
                    out.push(String::from_utf16_lossy(&buf[..len as usize]));
                }
            }
            Some(out)
        }
    }

    /// 「别记我」标记：密码管理器等会打这两个格式
    fn excluded() -> bool {
        unsafe {
            let f1 = reg("ExcludeClipboardContentFromMonitorProcessing");
            if f1 != 0 && IsClipboardFormatAvailable(f1).is_ok() {
                return true;
            }
            let f2 = reg("CanIncludeInClipboardHistory");
            if f2 != 0 && IsClipboardFormatAvailable(f2).is_ok() {
                // 这个格式的数据是 DWORD：0 = 不要进历史
                if let Ok(h) = GetClipboardData(f2) {
                    let p = GlobalLock(windows::Win32::Foundation::HGLOBAL(h.0)) as *const u32;
                    if !p.is_null() {
                        let v = *p;
                        let _ = GlobalUnlock(windows::Win32::Foundation::HGLOBAL(h.0));
                        if v == 0 {
                            return true;
                        }
                    }
                }
            }
            false
        }
    }

    /// 看一眼当前剪贴板，攒成一条记录。
    /// 打开失败 → Busy；打开了但没内容 / 被标记「别记我」→ Skip。
    pub fn sniff(seq: u32) -> Sniff {
        let Some(out) = with_clipboard(|| -> Option<Item> {
            unsafe {
                if excluded() {
                    return None;
                }
                if let Some(t) = read_text() {
                    let t: String = t.chars().take(MAX_CHARS).collect();
                    if t.trim().is_empty() {
                        return None;
                    }
                    mirror_put(seq, &t);
                    return Some(Item {
                        seq,
                        kind: "text",
                        chars: t.chars().count(),
                        preview: preview_of(&t),
                        files: 0,
                        at: clock::unix_ms(),
                    });
                }
                if let Some(files) = read_files() {
                    let names: Vec<String> = files
                        .iter()
                        .map(|p| {
                            std::path::Path::new(p)
                                .file_name()
                                .map(|s| s.to_string_lossy().to_string())
                                .unwrap_or_else(|| p.clone())
                        })
                        .collect();
                    let preview = if names.len() > 1 {
                        format!("{} 等 {} 个文件", names[0], names.len())
                    } else {
                        names.first().cloned().unwrap_or_default()
                    };
                    return Some(Item {
                        seq,
                        kind: "files",
                        preview,
                        chars: 0,
                        files: names.len(),
                        at: clock::unix_ms(),
                    });
                }
                if IsClipboardFormatAvailable(CF_DIB).is_ok() {
                    return Some(Item {
                        seq,
                        kind: "image",
                        preview: "一张图片".into(),
                        chars: 0,
                        files: 0,
                        at: clock::unix_ms(),
                    });
                }
                None
            }
        }) else {
            return Sniff::Busy;
        };
        match out {
            Some(item) => Sniff::Item(item),
            None => Sniff::Skip,
        }
    }

    pub fn peek_item(seq: u32) -> Option<String> {
        MIRROR
            .lock()
            .ok()?
            .iter()
            .find(|(s, _)| *s == seq)
            .map(|(_, t)| t.clone())
    }

    pub fn set_text(s: &str) -> Result<(), String> {
        let w: Vec<u16> = wide(s);
        let bytes = w.len() * 2;
        unsafe {
            let h =
                GlobalAlloc(GMEM_MOVEABLE, bytes).map_err(|e| format!("GlobalAlloc 失败：{e}"))?;
            let guard = MemGuard(Some(h));
            let p = GlobalLock(h);
            if p.is_null() {
                return Err("GlobalLock 失败".into()); // guard 负责 GlobalFree
            }
            std::ptr::copy_nonoverlapping(w.as_ptr() as *const u8, p as *mut u8, bytes);
            let _ = GlobalUnlock(h);

            let _clip = open_clipboard().ok_or_else(|| "打开剪贴板失败".to_string())?;
            if EmptyClipboard().is_err() {
                return Err("清空剪贴板失败".into()); // guard 负责 GlobalFree，_clip 负责 Close
            }
            if SetClipboardData(CF_UNICODETEXT, HANDLE(h.0)).is_err() {
                return Err("写入剪贴板失败".into());
            }
            guard.forget(); // 所有权已交给系统
            drop(_clip);
            // 记下"这次是我们自己写的"：下个 tick 看到这个序号就不入列
            own_seq_set(GetClipboardSequenceNumber());
        }
        Ok(())
    }

    /// 把一张图的 DIB 字节放进剪贴板（截图模块用）。
    /// 和 set_text 走同一套「自己写的要认出来」：放完记下新序号，
    /// 否则截图会同时出现在中转站列表里，看起来像用户自己复制的。
    pub fn set_dib(dib: &[u8]) -> Result<(), String> {
        let bytes = dib.len();
        if bytes < 40 {
            return Err("DIB 太短".into());
        }
        unsafe {
            let h =
                GlobalAlloc(GMEM_MOVEABLE, bytes).map_err(|e| format!("GlobalAlloc 失败：{e}"))?;
            let guard = MemGuard(Some(h));
            let p = GlobalLock(h);
            if p.is_null() {
                return Err("GlobalLock 失败".into());
            }
            std::ptr::copy_nonoverlapping(dib.as_ptr(), p as *mut u8, bytes);
            let _ = GlobalUnlock(h);

            let _clip = open_clipboard().ok_or_else(|| "打开剪贴板失败".to_string())?;
            if EmptyClipboard().is_err() {
                return Err("清空剪贴板失败".into());
            }
            if SetClipboardData(CF_DIB, HANDLE(h.0)).is_err() {
                return Err("写入剪贴板失败".into());
            }
            guard.forget();
            drop(_clip);
            own_seq_set(GetClipboardSequenceNumber());
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod sys {
    use super::*;
    pub fn sequence() -> u32 {
        0
    }
    pub fn own_seq_is(_seq: u32) -> bool {
        false
    }
    pub fn sniff(_seq: u32) -> Sniff {
        Sniff::Skip
    }
    pub fn text_now() -> Option<String> {
        None
    }
    pub fn peek_item(_seq: u32) -> Option<String> {
        None
    }
    pub fn set_text(_s: &str) -> Result<(), String> {
        Err("这个平台没有剪贴板".into())
    }
    pub fn set_dib(_dib: &[u8]) -> Result<(), String> {
        Err("这个平台没有剪贴板".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_flattens_and_clips() {
        let long = "a".repeat(200);
        let p = preview_of(&format!("第一行\n第二行\t{long}"));
        assert!(p.starts_with("第一行 第二行"));
        assert!(p.ends_with('…'));
        assert_eq!(p.chars().count(), PREVIEW_CHARS + 1);
    }

    #[test]
    fn preview_keeps_short_text_whole() {
        assert_eq!(preview_of("  hello  "), "hello");
    }

    #[test]
    fn mirror_keeps_newest_and_dedupes() {
        mirror_put(7, "旧");
        mirror_put(8, "新");
        mirror_put(7, "改了");
        let m = MIRROR.lock().unwrap();
        assert_eq!(m[0].0, 7);
        assert_eq!(m[0].1, "改了");
        assert_eq!(m.iter().filter(|(s, _)| *s == 7).count(), 1);
    }
}
