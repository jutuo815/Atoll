// 剪贴板中转站（模块 id: clipboard，跟长条配置里的名字对齐；旧配置的 "tray" 由 config 迁移）
//
// 方案 §3.3：
//   · 每 2s 问一次 `GetClipboardSequenceNumber`，序号变了才真的打开剪贴板读一次；
//   · 文字 / 图片 / 文件都收，写进岛自己的 SQLite + 文件副本（见 stash.rs）；
//   · 条目带来源应用（剪贴板所有者进程）、时间；默认留 200 条 / 30 天，可调；
//   · 钉住的不清理；应用黑名单（密码管理器等）与 Windows「别记我」标记直接跳过。
//
// 点某一条 = 把内容（文字 / 图片 / 文件）重新放回剪贴板，这是「中转站」的用处。

use serde_json::{json, Value};
use std::sync::Mutex;
use std::time::Duration;

use crate::engine::module::{Cost, Module};
use crate::modules::stash::{self, StashStore};

/// 单条文字最多记这么多字符（超长截断）
const MAX_CHARS: usize = 256 * 1024;
/// 一次最多收多少个文件 / 图片最大字节
const MAX_FILES: usize = 20;
const MAX_IMAGE_BYTES: usize = 32 * 1024 * 1024;

/// 一次剪贴板嗅探的结果。
/// 必须区分「打开失败（Busy）」和「打开了但没有可记的内容（Skip）」：
/// 前者不能推进 last_seq，否则占着剪贴板的那一瞬间就漏掉一条。
enum Sniff {
    Item(Captured),
    Skip,
    Busy,
}

#[derive(Clone, Debug)]
struct Captured {
    kind: &'static str,
    text: Option<String>,
    files: Vec<String>,
    dib: Option<Vec<u8>>,
    source: String,
}

pub struct Clipboard {
    state: Mutex<State>,
    cfg: crate::modules::CfgHandle,
}

struct State {
    last_seq: u32,
}

impl Clipboard {
    fn new(cfg: crate::modules::CfgHandle) -> Self {
        Self {
            state: Mutex::new(State {
                // 从当前序号起步：启动前剪贴板里已有的内容不重复收录一次
                last_seq: sys::sequence(),
            }),
            cfg,
        }
    }
}

fn source_blacklisted(source: &str, blacklist: &[String]) -> bool {
    let s = source.trim().trim_end_matches(".exe").to_ascii_lowercase();
    if s.is_empty() {
        return false;
    }
    blacklist
        .iter()
        .any(|b| b.trim().trim_end_matches(".exe").eq_ignore_ascii_case(&s))
}

impl Module for Clipboard {
    fn id(&self) -> &'static str {
        "clipboard"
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
        let (auto_capture, max_items, max_days, blacklist, hotkey, capture_types, max_text_mb, max_image_mb, max_storage_gb) = {
            let c = self
                .cfg
                .lock()
                .map_err(|_| "配置锁坏了".to_string())?;
            (
                c.stash.auto_capture,
                c.stash.max_items.max(1),
                c.stash.max_days.max(1),
                c.stash.blacklist.clone(),
                c.stash.hotkey.clone(),
                c.stash.capture_types.clone(),
                c.stash.max_text_mb,
                c.stash.max_image_mb,
                c.stash.max_storage_gb,
            )
        };

        let type_on = |kind: &str| {
            capture_types.is_empty()
                || capture_types
                    .iter()
                    .any(|t| t.eq_ignore_ascii_case(kind))
        };
        let text_limit = (max_text_mb.max(1) as u64) * 1024 * 1024;
        let image_limit = (max_image_mb.max(1) as u64) * 1024 * 1024;
        let storage_limit = (max_storage_gb.max(1) as u64) * 1024 * 1024 * 1024;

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
                    Sniff::Item(cap) => {
                        st.last_seq = seq;
                        // 按配置的收录类型 / 单条大小上限过滤；没勾选的类型直接不收录
                        let kind_key = match cap.kind {
                            "files" => "file",
                            other => other,
                        };
                        let size_ok = match cap.kind {
                            "text" => cap.text.as_deref().map(|t| t.len() as u64 <= text_limit).unwrap_or(false),
                            "image" => cap.dib.as_deref().map(|d| d.len() as u64 <= image_limit).unwrap_or(false),
                            _ => true,
                        };
                        if auto_capture && !source_blacklisted(&cap.source, &blacklist) && type_on(kind_key) && size_ok {
                            // 文件条目：复制在全局锁外完成（见 stash::insert_into），锁内只做登记与清理
                            let res = if cap.kind == "files" {
                                stash::insert_into(&cap.files, &cap.source).and_then(|_| {
                                    stash::with_store(|store| {
                                        store.prune(max_items, max_days);
                                        Ok(())
                                    })
                                })
                            } else {
                                stash::with_store(|store| {
                                    store_captured(store, &cap).map(|_| store.prune(max_items, max_days))
                                })
                            };
                            if let Err(e) = res {
                                crate::log_line(&format!("[clipboard] 收录失败：{e}"));
                            }
                            // 收录后按总存储上限清理（钉住的不动）
                            stash::enforce_storage_quota(storage_limit);
                        }
                    }
                    Sniff::Skip => st.last_seq = seq,
                    // 剪贴板正被别的程序占着：**不推进 last_seq**，下个 tick 再读，
                    // 否则这一次复制的内容就永远丢了
                    Sniff::Busy => {}
                }
            }
        }

        let (items, (total, pinned)) = stash::with_store(|store| {
            Ok((store.list(60, ""), store.count()))
        })?;

        Ok(json!({
            "items": items,
            "count": total,
            "shown": items.len(),
            "pinned": pinned,
            "watching": auto_capture,
            "hotkey": hotkey,
            "max_items": max_items,
            "max_days": max_days,
            "note": if total == 0 {
                "还没抓到内容：复制点文字、图片或文件试试；也可以把文件拖到长条上".to_string()
            } else {
                format!("保留最近 {max_items} 条 / {max_days} 天 · 钉住的不清理 · 只存在本机，不上传")
            },
            "source": "系统剪贴板（按序号轮询）",
        }))
    }
}

fn store_captured(store: &StashStore, cap: &Captured) -> Result<i64, String> {
    match cap.kind {
        "text" => store.insert_text(cap.text.as_deref().unwrap_or(""), &cap.source),
        "image" => {
            let dib = cap.dib.as_deref().ok_or_else(|| "图片数据没读到".to_string())?;
            let (png, w, h) = crate::engine::shot::dib_to_png(dib)?;
            store.insert_image_png(&png, w, h, &cap.source)
        }
        "files" => store.insert_files(&cap.files, &cap.source),
        _ => Err("不认识的内容类型".into()),
    }
}

pub fn module(cfg: crate::modules::CfgHandle) -> Box<dyn Module> {
    Box::new(Clipboard::new(cfg))
}

/// 把某一条重新放回剪贴板（文字 / 图片 / 文件都行）
pub fn copy_item(id: i64) -> Result<String, String> {
    stash::with_store(|store| {
        let item = store.get(id).ok_or_else(|| "这条已经不在了".to_string())?;
        let kind = item["kind"].as_str().unwrap_or("");
        match kind {
            "text" => {
                let body = item["body"].as_str().unwrap_or("");
                sys::set_text(body)?;
                Ok(format!("已复制回剪贴板（{} 字）", body.chars().count()))
            }
            "image" => {
                let path = store.image_path(id).ok_or_else(|| "图片副本不在了".to_string())?;
                crate::engine::shot::copy_png_to_clipboard(&path)?;
                Ok("图片已复制回剪贴板".into())
            }
            "files" => {
                let paths = store.stored_files(id);
                if paths.is_empty() {
                    return Err("文件副本不在了".into());
                }
                set_files(&paths)?;
                Ok(format!("已复制回剪贴板（{} 个文件）", paths.len()))
            }
            _ => Err("不认识的内容类型".into()),
        }
    })
}

/// 把一张图的 DIB 字节放进剪贴板（截图模块用）。
/// 走同一套「自己写的要认出来」：放完记下新序号，不当中转站里的新一条。
pub fn set_dib(dib: &[u8]) -> Result<(), String> {
    sys::set_dib(dib)
}

/// 把一段文字放进剪贴板（截图「译」的结果直接可粘）。
pub fn set_text(text: &str) -> Result<usize, String> {
    sys::set_text(text)?;
    Ok(text.chars().count())
}

/// 把一批文件路径放进剪贴板（CF_HDROP），别的程序可以直接粘。
pub fn set_files(paths: &[std::path::PathBuf]) -> Result<(), String> {
    sys::set_files(paths)
}

/// 当前剪贴板里的**文字**（搜索小窗的「搜剪贴板」用它）。
///
/// 只读一次、不记入中转站：这是"我现在想搜这段字"，不是"我复制过它"。
pub fn current_text() -> Result<String, String> {
    match sys::text_now() {
        Some(t) if !t.trim().is_empty() => Ok(t),
        _ => Err("剪贴板里没有文字（图片和文件搜不了）".into()),
    }
}

/// 我们自己写剪贴板时产生的序号：fetch 见到它就跳过，不要把自己写回去的内容再记一条。
/// 存一串而不是一个：连着写两次时前一次的序号不能被覆盖。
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

#[cfg(windows)]
mod sys {
    use super::*;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, GlobalFree, HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardOwner,
        GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard,
        RegisterClipboardFormatW, SetClipboardData,
    };
    use windows::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Shell::DragQueryFileW;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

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
    const CF_DIBV5: u32 = 17;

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
            for i in 0..n.min(MAX_FILES as u32) {
                let mut buf = [0u16; 1024];
                let len = DragQueryFileW(hdrop, i, Some(&mut buf));
                if len > 0 {
                    out.push(String::from_utf16_lossy(&buf[..len as usize]));
                }
            }
            Some(out)
        }
    }

    /// 当前剪贴板里图片的 DIB 原始字节（CF_DIB，取不到再试 CF_DIBV5）
    fn read_dib() -> Option<Vec<u8>> {
        unsafe {
            let fmt = if IsClipboardFormatAvailable(CF_DIB).is_ok() {
                CF_DIB
            } else if IsClipboardFormatAvailable(CF_DIBV5).is_ok() {
                CF_DIBV5
            } else {
                return None;
            };
            let h = GetClipboardData(fmt).ok()?;
            let hg = HGLOBAL(h.0);
            let size = GlobalSize(hg) as usize;
            if !(40..=MAX_IMAGE_BYTES).contains(&size) {
                return None;
            }
            let p = GlobalLock(hg) as *const u8;
            if p.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(p, size).to_vec();
            let _ = GlobalUnlock(hg);
            Some(bytes)
        }
    }

    /// 剪贴板内容来自哪个进程（exe 名，不带 .exe）；拿不到就空串
    pub fn source_app() -> String {
        unsafe {
            let Ok(hwnd) = GetClipboardOwner() else {
                return String::new();
            };
            if hwnd.0.is_null() {
                return String::new();
            }
            let mut pid = 0u32;
            let tid = GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let _ = tid;
            if pid == 0 {
                return String::new();
            }
            let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return String::new();
            };
            let mut buf = [0u16; 512];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(
                h,
                PROCESS_NAME_WIN32,
                windows::core::PWSTR(buf.as_mut_ptr()),
                &mut len,
            );
            let _ = CloseHandle(h);
            if ok.is_err() || len == 0 {
                return String::new();
            }
            let full = String::from_utf16_lossy(&buf[..len as usize]);
            std::path::Path::new(&full)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default()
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
                // 这个格式的数据是 DWORD：0 = 不要进历史。
                // 先确认块大小 >= 4 再读，避免小块 / 空句柄上越界；并按未对齐读取，不假设内存对齐。
                if let Ok(h) = GetClipboardData(f2) {
                    let hg = HGLOBAL(h.0);
                    if GlobalSize(hg) as usize >= 4 {
                        let p = GlobalLock(hg) as *const u32;
                        if !p.is_null() {
                            let v = std::ptr::read_unaligned(p);
                            let _ = GlobalUnlock(hg);
                            if v == 0 {
                                return true;
                            }
                        }
                    }
                }
            }
            false
        }
    }

    /// 看一眼当前剪贴板，攒成一条记录。
    /// 打开失败 → Busy；打开了但没内容 / 被标记「别记我」→ Skip。
    pub fn sniff(_seq: u32) -> Sniff {
        let Some(out) = with_clipboard(|| -> Option<Captured> {
            if excluded() {
                return None;
            }
            let source = source_app();
                if let Some(t) = read_text() {
                    let t: String = t.chars().take(MAX_CHARS).collect();
                    if t.trim().is_empty() {
                        return None;
                    }
                    return Some(Captured {
                        kind: "text",
                        text: Some(t),
                        files: Vec::new(),
                        dib: None,
                        source,
                    });
                }
                if let Some(files) = read_files() {
                    if files.is_empty() {
                        return None;
                    }
                    return Some(Captured {
                        kind: "files",
                        text: None,
                        files,
                        dib: None,
                        source,
                    });
                }
                if let Some(dib) = read_dib() {
                    return Some(Captured {
                        kind: "image",
                        text: None,
                        files: Vec::new(),
                        dib: Some(dib),
                        source,
                    });
                }
            None
        }) else {
            return Sniff::Busy;
        };
        match out {
            Some(item) => Sniff::Item(item),
            None => Sniff::Skip,
        }
    }

    fn put_bytes(fmt: u32, bytes: &[u8]) -> Result<(), String> {
        unsafe {
            let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len())
                .map_err(|e| format!("GlobalAlloc 失败：{e}"))?;
            let guard = MemGuard(Some(h));
            let p = GlobalLock(h);
            if p.is_null() {
                return Err("GlobalLock 失败".into());
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p as *mut u8, bytes.len());
            let _ = GlobalUnlock(h);

            let _clip = open_clipboard().ok_or_else(|| "打开剪贴板失败".to_string())?;
            if EmptyClipboard().is_err() {
                return Err("清空剪贴板失败".into());
            }
            if SetClipboardData(fmt, HANDLE(h.0)).is_err() {
                return Err("写入剪贴板失败".into());
            }
            guard.forget(); // 所有权已交给系统
            drop(_clip);
            // 记下"这次是我们自己写的"：下个 tick 看到这个序号就不入列
            own_seq_set(GetClipboardSequenceNumber());
        }
        Ok(())
    }

    pub fn set_text(s: &str) -> Result<(), String> {
        let w: Vec<u16> = wide(s);
        let bytes: Vec<u8> = w.iter().flat_map(|u| u.to_le_bytes()).collect();
        put_bytes(CF_UNICODETEXT, &bytes)
    }

    /// 把一张图的 DIB 字节放进剪贴板（截图模块用）。
    pub fn set_dib(dib: &[u8]) -> Result<(), String> {
        if dib.len() < 40 {
            return Err("DIB 太短".into());
        }
        put_bytes(CF_DIB, dib)
    }

    /// 把一批文件路径放进剪贴板（CF_HDROP）。
    /// 结构：DROPFILES(20 字节，pFiles=20, fWide=1) + 每路径以 \0 结尾 + 末尾再一个 \0。
    pub fn set_files(paths: &[std::path::PathBuf]) -> Result<(), String> {
        if paths.is_empty() {
            return Err("没有文件可复制".into());
        }
        let mut payload: Vec<u8> = Vec::new();
        let mut head = [0u8; 20];
        head[0..4].copy_from_slice(&20u32.to_le_bytes()); // pFiles
        head[16..20].copy_from_slice(&1u32.to_le_bytes()); // fWide = 1
        payload.extend_from_slice(&head);
        for p in paths {
            for u in p.display().to_string().encode_utf16() {
                payload.extend_from_slice(&u.to_le_bytes());
            }
            payload.extend_from_slice(&0u16.to_le_bytes());
        }
        payload.extend_from_slice(&0u16.to_le_bytes());
        put_bytes(CF_HDROP, &payload)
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
    pub fn set_text(_s: &str) -> Result<(), String> {
        Err("这个平台没有剪贴板".into())
    }
    pub fn set_dib(_dib: &[u8]) -> Result<(), String> {
        Err("这个平台没有剪贴板".into())
    }
    pub fn set_files(_paths: &[std::path::PathBuf]) -> Result<(), String> {
        Err("这个平台没有剪贴板".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blacklist_matches_process_name_case_and_exe() {
        let bl = vec!["KeePassXC".to_string(), "1password.exe".to_string()];
        assert!(source_blacklisted("keepassxc", &bl));
        assert!(source_blacklisted("KeePassXC.exe", &bl));
        assert!(source_blacklisted("1Password", &bl));
        assert!(!source_blacklisted("chrome", &bl));
        assert!(!source_blacklisted("", &bl));
    }
}