// 全局热键：每个热键一条专用线程（RegisterHotKey 把 WM_HOTKEY 投到注册它的线程队列），
// 独立 HOTKEY_ID，退出时可注销（见 unregister_all）。
//
// 绑定的解析支持修饰键 Alt/Ctrl/Shift/Win + 字母 a–z、数字 0–9、f1–f12、` . space tab 等。
// 认不出来的写法直接返回 Err —— 以前静默回退到 0xC0 会和别的热键撞 ID/键位，注册必然失败。

#[cfg(windows)]
use std::sync::atomic::{AtomicI32, Ordering};
#[cfg(windows)]
use std::sync::Mutex;
#[cfg(windows)]
use std::thread;

/// 当前绑定的解析结果：修饰键 + 虚拟键码
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Binding {
    pub modifiers: u32,
    pub vk: u32,
}

/// 解析按键部分（不含修饰键）。认不出来返回 None。
fn parse_key(k: &str) -> Option<u32> {
    let s = k.trim();
    match s {
        "`" | "·" | "backquote" | "oem_3" => Some(0xC0),
        "." | "period" => Some(0xBE),
        "," | "comma" => Some(0xBC),
        "space" | "spacebar" => Some(0x20),
        "tab" => Some(0x09),
        "enter" | "return" => Some(0x0D),
        _ if s.len() == 1 => {
            let b = s.as_bytes()[0];
            if b.is_ascii_alphabetic() {
                Some(b.to_ascii_uppercase() as u32)
            } else if b.is_ascii_digit() {
                Some(b as u32)
            } else {
                None
            }
        }
        _ if s.starts_with('f') => s[1..]
            .parse::<u32>()
            .ok()
            .filter(|&n| (1..=12).contains(&n))
            .map(|n| 0x6F + n),
        _ => None,
    }
}

/// `"Alt+`"` / `"Ctrl+Shift+."` / `"Alt+S"` → Binding。认不出来返回 Err（不静默回退）。
pub fn parse(spec: &str) -> Result<Binding, String> {
    let s = spec.trim().to_ascii_lowercase();
    if s.is_empty() {
        return Err("热键是空的".into());
    }
    let mut modifiers = 0u32;
    let mut vk: Option<u32> = None;
    for part in s.split('+') {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        match p {
            "alt" => modifiers |= 1, // MOD_ALT
            "ctrl" | "control" => modifiers |= 2,
            "shift" => modifiers |= 4,
            "win" | "super" | "meta" => modifiers |= 8, // MOD_WIN
            _ => match parse_key(p) {
                Some(code) => {
                    if vk.is_some() {
                        return Err(format!("热键 {spec} 里出现了多个主键"));
                    }
                    vk = Some(code);
                }
                None => return Err(format!("认不出热键 {spec} 里的「{p}」")),
            },
        }
    }
    let Some(vk) = vk else {
        return Err(format!("热键 {spec} 没有主键"));
    };
    if modifiers == 0 {
        return Err(format!("热键 {spec} 缺少修饰键（至少 Alt / Ctrl / Shift / Win 之一）"));
    }
    Ok(Binding {
        modifiers: modifiers | 0x4000, // MOD_NOREPEAT：按住不放不会连发一串
        vk,
    })
}

/// 已注册热键的 (id, 注册线程 tid, join handle)，退出或重注册时确保旧线程先退出再释放
#[cfg(windows)]
struct Registered {
    id: i32,
    tid: u32,
    join: Option<thread::JoinHandle<()>>,
}

#[cfg(windows)]
static HOTKEYS: Mutex<Vec<Registered>> = Mutex::new(Vec::new());
#[cfg(windows)]
static NEXT_ID: AtomicI32 = AtomicI32::new(0x15);

/// 启动热键线程。`on_hotkey` 在热键线程里被调用，别在里面干重活。
pub fn setup<F>(spec: &str, on_hotkey: F) -> Result<Binding, String>
where
    F: Fn() + Send + 'static,
{
    let binding = parse(spec)?;
    let spec_own = spec.to_string();

    #[cfg(windows)]
    {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
        };
        use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY};

        let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = std::sync::mpsc::channel::<Result<u32, String>>();
        let join = thread::Builder::new()
            .name(format!("hotkey-{id}"))
            .spawn(move || unsafe {
                // 注册要在这个线程里做，消息才会回到这里
                let ok = RegisterHotKey(
                    None,
                    id,
                    HOT_KEY_MODIFIERS(binding.modifiers),
                    binding.vk,
                );
                if ok.is_err() {
                    let _ = tx.send(Err(format!(
                        "热键 {} 注册失败（可能被别的程序占了）",
                        spec_own
                    )));
                    return;
                }
                let tid = windows::Win32::System::Threading::GetCurrentThreadId();
                if tx.send(Ok(tid)).is_err() {
                    // 接收端已超时放弃：立刻注销晚到的热键，线程退出，绝不留下管理表外的孤儿热键。
                    let _ = UnregisterHotKey(None, id);
                    return;
                }
                let mut msg = MSG::default();
                // GetMessageW 返回 0 = WM_QUIT，-1 = 出错；只有 >0 才继续取消息，
                // 错误返回也必须退出，避免 -1 不死循环。
                while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                    if msg.message == WM_HOTKEY && msg.wParam.0 as i32 == id {
                        on_hotkey();
                    }
                }
                // UnregisterHotKey(None, id) 必须在注册它的同一线程里调才有效
                let _ = UnregisterHotKey(None, id);
            })
            .map_err(|e| e.to_string())?;

        match rx.recv_timeout(std::time::Duration::from_secs(3)) {
            Ok(Ok(tid)) => {
                HOTKEYS
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(Registered {
                        id,
                        tid,
                        join: Some(join),
                    });
                Ok(binding)
            }
            Ok(Err(e)) => {
                let _ = join.join();
                Err(e)
            }
            Err(_) => {
                // 不 join 卡死的系统调用以免冻住调用方；线程若稍后注册成功，会因 rx 已 drop
                // 导致 tx.send 失败而自行注销退出，不会泄漏到 HOTKEYS 表之外。
                Err("热键线程没起来".into())
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (binding, spec_own, on_hotkey);
        Err("只有 Windows 有全局热键".into())
    }
}

/// 退出或重注册前注销全部热键：投 WM_QUIT 并等待线程真退出（避免旧注册尚未释放就撞键）。
pub fn unregister_all() {
    #[cfg(windows)]
    {
        use std::sync::mpsc::channel;
        use std::thread::sleep;
        use std::time::Duration;
        use windows::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_QUIT};
        let list: Vec<Registered> = HOTKEYS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
            .collect();
        for mut reg in list {
            let _ = reg.id;
            // 线程可能还没进入消息循环 / 正在退出：PostThreadMessageW 失败短暂重试，最多 3 次、间隔 20ms。
            let mut posted = false;
            for attempt in 0..3 {
                posted = unsafe { PostThreadMessageW(reg.tid, WM_QUIT, None, None) }.is_ok();
                if posted {
                    break;
                }
                if attempt < 2 {
                    sleep(Duration::from_millis(20));
                }
            }
            let _ = posted;
            if let Some(j) = reg.join.take() {
                // 有界 join：最多等 500ms，超时放手让线程自然退出，避免卡死配置保存或应用退出。
                let (tx, rx) = channel::<()>();
                let wait = std::thread::Builder::new()
                    .name("hotkey-join-wait".into())
                    .spawn(move || {
                        let _ = j.join();
                        let _ = tx.send(());
                    });
                if wait.is_ok() {
                    let _ = rx.recv_timeout(Duration::from_millis(500));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alt_backquote_is_the_default() {
        let b = parse("Alt+`").unwrap();
        assert_eq!(b.vk, 0xC0, "反引号键");
        assert_eq!(b.modifiers & 1, 1, "带 Alt");
        assert_eq!(b.modifiers & 0x4000, 0x4000, "带 NOREPEAT");
    }

    #[test]
    fn parse_is_case_and_space_tolerant() {
        assert_eq!(parse(" alt + ` ").unwrap(), parse("Alt+`").unwrap());
        assert_eq!(parse("CTRL+SHIFT+F1").unwrap().vk, 0x70);
        assert_eq!(parse("Ctrl+Shift+F1").unwrap().modifiers & 6, 6, "Ctrl + Shift 都在");
    }

    #[test]
    fn letters_digits_and_fkeys_are_parsed() {
        assert_eq!(parse("Alt+S").unwrap().vk, 0x53, "Alt+S 必须解析成 S 键");
        assert_eq!(parse("Alt+s").unwrap().vk, 0x53, "大小写不敏感");
        assert_eq!(parse("Ctrl+0").unwrap().vk, 0x30);
        assert_eq!(parse("Ctrl+9").unwrap().vk, 0x39);
        assert_eq!(parse("Alt+F12").unwrap().vk, 0x7B);
        assert_eq!(parse("Ctrl+Space").unwrap().vk, 0x20);
        assert_eq!(parse("Alt+Tab").unwrap().vk, 0x09);
        assert_eq!(parse("Win+Shift+A").unwrap().modifiers & 8, 8);
    }

    #[test]
    fn unknown_spec_is_an_error_not_a_silent_fallback() {
        assert!(parse("Hyper+Q").is_err(), "不认识的修饰键要报错");
        assert!(parse("Alt+Nope").is_err(), "不认识的主键要报错");
        assert!(parse("S").is_err(), "没有修饰键不算合法全局热键");
        assert!(parse("Alt+F13").is_err(), "F13 不存在");
        assert!(parse("Alt+`+S").is_err(), "多个主键要报错");
    }
}