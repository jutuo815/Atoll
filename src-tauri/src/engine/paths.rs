// 这台机器上「Atoll 的东西放哪儿」——只有这一处回答，别处不要自己拼 APPDATA。
//
// 为什么单独拎出来：配置、图标缓存、假期缓存、索引、截图、额度文件、日志
// 各自都写过一遍 `APPDATA\island\...`，改个名字要改七处，改漏一处就分叉。
//
// 定名 Atoll 之后目录从 `%APPDATA%\atoll` 改成 `%APPDATA%\atoll`。
// 老用户机器上原来的目录里有配置、图标缓存、索引、截图，**首次启动整目录搬过去**
// （先试 rename，跨卷或被占用失败就退化成递归复制），不让人重配一遍。

use std::path::PathBuf;
use std::sync::OnceLock;

/// 旧名字的数据目录（只在迁移时用一次）
const LEGACY: &str = "island";
/// 现在叫这个
const NAME: &str = "atoll";

fn appdata() -> PathBuf {
    #[cfg(windows)]
    {
        std::env::var("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("."))
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var("HOME")
            .map(|h| PathBuf::from(h).join("Library/Application Support"))
            .unwrap_or_else(|_| PathBuf::from("."))
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        std::env::var("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|_| std::env::var("HOME").map(|h| PathBuf::from(h).join(".config")))
            .unwrap_or_else(|_| PathBuf::from("."))
    }
}

/// 数据根目录 `%APPDATA%\atoll`（第一次访问时顺手做老目录迁移）
pub fn data_dir() -> PathBuf {
    static READY: OnceLock<()> = OnceLock::new();
    READY.get_or_init(|| {
        let base = appdata();
        let new = base.join(NAME);
        let old = base.join(LEGACY);
        if !new.exists() && old.exists() && std::fs::rename(&old, &new).is_err() {
            let _ = copy_tree(&old, &new);
        }
        let _ = std::fs::create_dir_all(&new);
    });
    appdata().join(NAME)
}

pub fn config_file() -> PathBuf {
    data_dir().join("config.json")
}

pub fn icons_dir() -> PathBuf {
    data_dir().join("icons")
}

pub fn holiday_dir() -> PathBuf {
    data_dir().join("holiday")
}

pub fn index_dir() -> PathBuf {
    data_dir().join("index")
}

pub fn shots_dir() -> PathBuf {
    data_dir().join("shots")
}

/// 额度模块的账号文件：API Key 与可选的登录会话 cookie（不放 config.json）
pub fn quota_accounts_file() -> PathBuf {
    data_dir().join("quota-accounts.json")
}

/// 剪贴板中转站：自己的 SQLite + 文件副本（原文件删了中转站还在）
pub fn stash_dir() -> PathBuf {
    data_dir().join("stash")
}

/// Agent 本地真实信号：任何 CLI / 脚本往这里写 `<app>.json`，岛上的环礁就会亮。
/// 协议见 docs/MODULE.md「Agent 信号」。
pub fn signals_dir() -> PathBuf {
    data_dir().join("signals")
}

/// 声明式 Agent 适配器目录（旧版）：`%APPDATA%\atoll\adapters\*.json`
/// v3 起已迁移到 `agents_dir()`，这里只保留给一次性迁移读取。
pub fn adapters_dir() -> PathBuf {
    data_dir().join("adapters")
}

/// 统一 Agent 注册表目录（v3 单一事实来源）：`%APPDATA%\atoll\agents\<id>.json`
/// 内置模板**不落盘**、不自动上岛；只有这里的文件才算「用户已添加的 Agent」，删文件 = 彻底移除。
pub fn agents_dir() -> PathBuf {
    data_dir().join("agents")
}

/// 和风天气 Ed25519 私钥（只留本机；绝不发给前端）
pub fn qweather_key_file() -> PathBuf {
    data_dir().join("qweather-ed25519-private.pem")
}

/// 和风天气分接口持久化缓存（按地点区分，防重启重复扣额度）
pub fn weather_cache_file() -> PathBuf {
    data_dir().join("weather-cache.json")
}

/// 和风天气按本地自然日统计的调用计数（软熔断用）
pub fn weather_quota_file() -> PathBuf {
    data_dir().join("weather-quota.json")
}

/// 日志：数据目录下的 `atoll-debug.log`（`ATOLL_LOG` 环境变量可以改到别处，调试用）
pub fn log_file() -> PathBuf {
    if let Some(p) = std::env::var("ATOLL_LOG").ok().filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    data_dir().join("atoll-debug.log")
}

/// 递归复制（跨卷 rename 会失败时兜底）。只用于一次性迁移，不追求性能。
fn copy_tree(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)?.flatten() {
        let src = entry.path();
        let dst = to.join(entry.file_name());
        if src.is_dir() {
            copy_tree(&src, &dst)?;
        } else {
            std::fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_path_stays_under_data_dir() {
        let base = data_dir();
        for p in [
            config_file(),
            icons_dir(),
            holiday_dir(),
            index_dir(),
            shots_dir(),
            quota_accounts_file(),
            stash_dir(),
            signals_dir(),
            qweather_key_file(),
            weather_cache_file(),
            weather_quota_file(),
        ] {
            assert!(p.starts_with(&base), "{} 应该落在 {} 下面", p.display(), base.display());
        }
    }

    #[test]
    fn file_names_are_stable() {
        // 这几个名字被文档和用户手改的文件引用，改名要连文档一起改
        assert!(quota_accounts_file().ends_with("quota-accounts.json"));
        assert!(config_file().ends_with("config.json"));
        assert!(log_file().ends_with("atoll-debug.log"));
        assert!(weather_cache_file().ends_with("weather-cache.json"));
        assert!(weather_quota_file().ends_with("weather-quota.json"));
    }
}
