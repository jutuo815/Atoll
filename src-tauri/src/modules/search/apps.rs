// 应用索引：开始菜单 / 桌面快捷方式 + exe 的扫描、落盘与按名/首字母查询。

use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const HIT_NOISE: &[&str] = &[
    "\\ebwebview\\",
    "\\webcache",
    "\\gpucache\\",
    "\\code cache\\",
    "\\service worker\\",
    "\\cache\\",
    "\\node_modules\\",
    "\\.git\\",
    "\\windows\\winsxs",
    "\\appdata\\local\\temp\\",
    "\\appdata\\local\\packages\\",
    "\\appdata\\local\\microsoft\\windows\\inetcache",
    // 系统盘里没人会拿这个名字去找东西，但量极大，会成片盖掉真结果
    "\\program files",
    "\\windows\\",
    "\\programdata\\",
    "\\$recycle.bin\\",
    "\\.cargo\\",
    "\\.rustup\\",
    "\\appdata\\local\\microsoft\\",
    // AppData 底下同名文件极多（各家客户端的缓存目录里都放一个 README），且几乎没人去那儿找文件
    "\\appdata\\",
];

pub(crate) fn noisy(path: &str) -> bool {
    let low = path.to_ascii_lowercase();
    HIT_NOISE.iter().any(|n| low.contains(n))
}

/// 写应用索引（开始菜单 / 桌面的快捷方式 + exe）：`名字<TAB>路径<TAB>首字母`
#[cfg(windows)]
fn scan_app_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(roaming) = std::env::var("APPDATA") {
        dirs.push(PathBuf::from(roaming).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    if let Ok(pd) = std::env::var("PROGRAMDATA") {
        dirs.push(PathBuf::from(pd).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    if let Ok(home) = std::env::var("USERPROFILE") {
        dirs.push(PathBuf::from(home).join("Desktop"));
    }
    if let Ok(public) = std::env::var("PUBLIC") {
        dirs.push(PathBuf::from(public).join("Desktop"));
    }
    dirs
}

#[cfg(not(windows))]
fn scan_app_dirs() -> Vec<PathBuf> {
    Vec::new()
}

fn walk_apps(dir: &Path, depth: usize, out: &mut Vec<(String, String)>) {
    if depth > 5 || out.len() > 600 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            walk_apps(&p, depth + 1, out);
            continue;
        }
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "lnk" | "exe" | "bat" | "cmd" | "url") {
            continue;
        }
        let name = p
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let low = name.to_ascii_lowercase();
        // 开始菜单里大量卸载 / 帮助 / 说明文档快捷方式，不是「应用」
        const JUNK: &[&str] = &[
            "uninstall",
            "卸载",
            "readme",
            "read me",
            "license",
            "release notes",
            "更新日志",
            "帮助",
            "help",
            "website",
            "官方网站",
        ];
        if name.trim().is_empty() || JUNK.iter().any(|j| low.contains(j)) {
            continue;
        }
        out.push((name, p.display().to_string()));
    }
}

/// 确保 `apps.idx` 存在且不旧于 APPS_TTL_SECS 秒；过期就重扫一遍开始菜单 / 桌面
fn ensure_apps_index(dir: &Path, apps_ttl_secs: u64) {
    let path = dir.join("apps.idx");
    let fresh = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .map(|d| d.as_secs() < apps_ttl_secs)
        .unwrap_or(false);
    if fresh {
        return;
    }
    let mut found: Vec<(String, String)> = Vec::new();
    for d in scan_app_dirs() {
        walk_apps(&d, 0, &mut found);
    }
    // 同名去重（用户开始菜单 + 公共开始菜单里常有同一份）
    let mut seen = std::collections::HashSet::new();
    let mut lines = String::new();
    for (name, path) in found {
        let key = name.to_ascii_lowercase();
        if !seen.insert(key) {
            continue;
        }
        let py = crate::engine::pinyin::initials(&name);
        lines.push_str(&format!("{name}\t{path}\t{py}\n"));
        if seen.len() >= 400 {
            break;
        }
    }
    let _ = std::fs::write(&path, lines);
}

pub(crate) fn query_apps(dir: &Path, q: &str, limit: usize, apps_ttl_secs: u64) -> Vec<Value> {
    ensure_apps_index(dir, apps_ttl_secs);
    let Ok(text) = std::fs::read_to_string(dir.join("apps.idx")) else {
        return Vec::new();
    };
    let q_py = q.chars().all(|c| c.is_ascii_lowercase()) && q.chars().any(|c| c.is_ascii_alphabetic());
    let mut hits: Vec<(u8, usize, Value)> = Vec::new();
    for line in text.lines() {
        let mut it = line.splitn(3, '\t');
        let (Some(name), Some(path), Some(py)) = (it.next(), it.next(), it.next()) else {
            continue;
        };
        let low = name.to_lowercase();
        let score = if low == q {
            Some(0)
        } else if low.starts_with(q) {
            Some(1)
        } else if low.contains(q) {
            Some(2)
        } else if q_py && py == q {
            Some(3)
        } else if q_py && py.starts_with(q) {
            Some(4)
        } else if q_py && py.contains(q) {
            Some(5)
        } else {
            None
        };
        if let Some(score) = score {
            hits.push((
                score,
                name.chars().count(),
                json!({
                    "name": name,
                    "path": path,
                    "dir": "应用",
                    "size": 0,
                    "mtime": 0,
                    "kind": "app",
                }),
            ));
        }
    }
    hits.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    hits.truncate(limit);
    hits.into_iter().map(|(_, _, v)| v).collect()
}
