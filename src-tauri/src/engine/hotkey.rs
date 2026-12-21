// 全局热键：一个线程、一个 RegisterHotKey、一个消息循环。
//
// 为什么单独开线程：RegisterHotKey 把 WM_HOTKEY 投递到**注册它的那个线程**的消息队列，
// 主线程被 Tauri 的事件循环占着，塞不进自己的 GetMessage；开一条专用线程最干净，
// 也不用 poll（不按键时它就一直睡着，零 CPU）。
//
// 现在的绑定只认 `Alt+\``（Alt + 数字行最左边那个键）。要加别的键就在 parse 里扩，
// 别把键名判断散到别处。

use std::sync::OnceLock;
use std::thread;

/// 当前绑定的解析结果：修饰键 + 虚拟键码
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Binding {
    pub modifiers: u32,
    pub vk: u32,
}

/// `"Alt+`"` / `"Ctrl+Shift+."` → Binding。认不出来就返回默认的 Alt+`。
pub fn parse(spec: &str) -> Binding {
    let s = spec.trim().to_ascii_lowercase();
    let mut modifiers = 0u32;
    let mut vk: Option<u32> = None;
    for part in s.split('+') {
        match part.trim() {
            "alt" => modifiers |= 1, // MOD_ALT
            "ctrl" | "control" => modifiers |= 2,
            "shift" => modifiers |= 4,
            "`" | "·" | "backquote" | "oem_3" => vk = Some(0xC0),
            "." | "period" => vk = Some(0xBE),
            "f1" => vk = Some(0x70),
            _ => {}
        }
    }
    Binding {
        modifiers: modifiers | 0x4000, // MOD_NOREPEAT：按住不放不会连发一串
        vk: vk.unwrap_or(0xC0),
    }
}

fn slot() -> &'static OnceLock<Binding> {
    static B: OnceLock<Binding> = OnceLock::new();
    &B
}

/// 启动热键线程。`on_hotkey` 在热键线程里被调用，别在里面干重活。
pub fn setup<F>(spec: &str, on_hotkey: F) -> Result<Binding, String>
where
    F: Fn() + Send + 'static,
{
    let binding = parse(spec);
    let spec_own = spec.to_string();
    let _ = slot().set(binding);

    #[cfg(windows)]
    {
        use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, HOT_KEY_MODIFIERS};
        use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY};

        const HOTKEY_ID: i32 = 0x15;

        let (tx, rx) = std::sync::mpsc::channel::<Result<(), String>>();
        thread::Builder::new()
            .name("hotkey".into())
            .spawn(move || unsafe {
                // 注册要在这个线程里做，消息才会回到这里
                let ok = RegisterHotKey(
                    None,
                    HOTKEY_ID,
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
                let _ = tx.send(Ok(()));
                eprintln!(
                    "[hotkey] tid={}",
                    windows::Win32::System::Threading::GetCurrentThreadId()
                );
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    if msg.message == WM_HOTKEY {
                        on_hotkey();
                    }
                }
            })
            .map_err(|e| e.to_string())?;

        match rx.recv_timeout(std::time::Duration::from_secs(3)) {
            Ok(Ok(())) => Ok(binding),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("热键线程没起来".into()),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = on_hotkey;
        Err("只有 Windows 有全局热键".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alt_backquote_is_the_default() {
        let b = parse("Alt+`");
        assert_eq!(b.vk, 0xC0, "反引号键");
        assert_eq!(b.modifiers & 1, 1, "带 Alt");
        assert_eq!(b.modifiers & 0x4000, 0x4000, "带 NOREPEAT");
    }

    #[test]
    fn parse_is_case_and_space_tolerant() {
        assert_eq!(parse(" alt + ` "), parse("Alt+`"));
        assert_eq!(parse("CTRL+SHIFT+F1").vk, 0x70);
        assert_eq!(parse("Ctrl+Shift+F1").modifiers & 6, 6, "Ctrl + Shift 都在");
    }

    #[test]
    fn unknown_spec_falls_back_instead_of_panicking() {
        let b = parse("Hyper+Q");
        assert_eq!(b.vk, 0xC0, "认不出来就用默认键，不至于开不了机");
    }
}
