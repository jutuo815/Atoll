// 剪贴板中转站（模块 id: clipboard）的持久化层
//
// 方案 §3.3：文字 / 图片 / 文件都能暂放；条目存岛自己的 SQLite（%APPDATA%\atoll\stash\stash.db），
// 图片和文件在 stash\files 里存副本（原文件删了中转站还在）。默认保留 200 条 / 30 天，可调；
// 钉住的条目不参与清理；敏感内容（密码管理器打「别记我」标记的）在 clipboard.rs 那一层就跳过。
//
// 这里只管存取，不碰系统剪贴板（放回剪贴板在 clipboard.rs 的 sys::set_*）。

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use crate::engine::clock;
use crate::engine::paths;

pub struct StashStore {
    conn: Connection,
    pub dir: PathBuf,
}

/// 全局唯一连接：所有读写经同一把 Mutex 串行化（单写者），避免每个命令新开连接、
/// 并发写撞 busy_timeout 丢条。初始化失败返回可读错误而不 panic。
fn global_store() -> &'static Result<Mutex<StashStore>, String> {
    static STORE: OnceLock<Result<Mutex<StashStore>, String>> = OnceLock::new();
    STORE.get_or_init(|| StashStore::open().map(Mutex::new))
}

fn now_ms() -> i64 {
    clock::unix_ms()
}

/// 文件名里只留安全字符（中文保留），其余换成下划线
fn safe_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric()
            || matches!(c, '.' | '-' | '_' | ' ')
            || ('\u{4e00}'..='\u{9fff}').contains(&c)
        {
            out.push(c);
        } else {
            out.push('_');
        }
    }
    let out = out.trim().trim_matches('.').to_string();
    if out.is_empty() {
        "file".into()
    } else {
        out.chars().take(80).collect()
    }
}

/// 校验 DB 里记录的副本文件名是纯文件名：不含 `..`、`/`、`\`，防止路径逃逸出 files 目录。
fn safe_stored_name(s: &str) -> bool {
    !s.is_empty() && !s.contains("..") && !s.contains('/') && !s.contains('\\')
}

/// 文本预览：换行压成空格，截到 90 字
pub fn preview_of(s: &str) -> String {
    let flat: String = s
        .chars()
        .map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c })
        .collect();
    let mut out: String = flat.trim().chars().take(90).collect();
    if flat.trim().chars().count() > 90 {
        out.push('…');
    }
    out
}

fn ago_text(ms: i64) -> String {
    let d = now_ms() - ms;
    if d < 60_000 {
        "刚刚".into()
    } else if d < 3_600_000 {
        format!("{} 分钟前", d / 60_000)
    } else if d < 86_400_000 {
        format!("{} 小时前", d / 3_600_000)
    } else {
        format!("{} 天前", d / 86_400_000)
    }
}

#[derive(Clone, Debug, Default)]
pub struct FileMeta {
    pub name: String,
    pub stored: String,
    pub size: u64,
    pub orig: String,
}

#[derive(Clone, Debug, Default)]
pub struct ImageMeta {
    pub file: String,
    pub w: u32,
    pub h: u32,
}

fn parse_meta(meta: &str) -> (Vec<FileMeta>, Option<ImageMeta>) {
    let Ok(v) = serde_json::from_str::<Value>(meta) else {
        return (Vec::new(), None);
    };
    let files = v["files"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .map(|f| FileMeta {
                    name: f["name"].as_str().unwrap_or("").to_string(),
                    stored: f["stored"].as_str().unwrap_or("").to_string(),
                    size: f["size"].as_u64().unwrap_or(0),
                    orig: f["orig"].as_str().unwrap_or("").to_string(),
                })
                .collect()
        })
        .unwrap_or_default();
    let image = v.get("image").and_then(|im| {
        if im.is_object() {
            Some(ImageMeta {
                file: im["file"].as_str().unwrap_or("").to_string(),
                w: im["w"].as_u64().unwrap_or(0) as u32,
                h: im["h"].as_u64().unwrap_or(0) as u32,
            })
        } else {
            None
        }
    });
    (files, image)
}

impl StashStore {
    pub fn open() -> Result<Self, String> {
        Self::open_in(&paths::stash_dir())
    }

    pub fn open_in(dir: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(dir.join("files")).map_err(|e| format!("建中转站目录失败：{e}"))?;
        crate::engine::secret::lock_down_path(dir);
        match Self::open_raw(dir) {
            Ok(s) => Ok(s),
            Err(first_err) => {
                // 数据库损坏时自动改名备份并尝试新建空库，避免进程启动或首次读写直接崩溃
                let db_path = dir.join("stash.db");
                if db_path.exists() {
                    let ts = now_ms();
                    let backup = dir.join(format!("stash.db.corrupt-{ts}"));
                    if std::fs::rename(&db_path, &backup).is_ok() {
                        let _ = std::fs::remove_file(dir.join("stash.db-wal"));
                        let _ = std::fs::remove_file(dir.join("stash.db-shm"));
                        eprintln!(
                            "[atoll] stash.db 打开失败（{first_err}），已备份到 {} 并重建空库",
                            backup.display()
                        );
                        return Self::open_raw(dir);
                    }
                }
                Err(first_err)
            }
        }
    }

    fn open_raw(dir: &Path) -> Result<Self, String> {
        let conn = Connection::open(dir.join("stash.db")).map_err(|e| format!("打开中转站库失败：{e}"))?;
        let _ = conn.busy_timeout(Duration::from_millis(600));
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             CREATE TABLE IF NOT EXISTS items (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               kind TEXT NOT NULL,
               body TEXT NOT NULL DEFAULT '',
               preview TEXT NOT NULL DEFAULT '',
               source TEXT NOT NULL DEFAULT '',
               created_at INTEGER NOT NULL,
               pinned INTEGER NOT NULL DEFAULT 0,
               meta TEXT NOT NULL DEFAULT '{}',
               ocr TEXT NOT NULL DEFAULT ''
             );
             CREATE INDEX IF NOT EXISTS idx_items_time ON items(created_at DESC);
             CREATE TABLE IF NOT EXISTS shot_ocr (
               name TEXT PRIMARY KEY,
               text TEXT NOT NULL,
               at INTEGER NOT NULL
             );",
        )
        .map_err(|e| format!("初始化中转站库失败：{e}"))?;
        Ok(Self {
            conn,
            dir: dir.to_path_buf(),
        })
    }

    fn files_dir(&self) -> PathBuf {
        self.dir.join("files")
    }

    // ── 写入 ───────────────────────────────────────────────

    pub fn insert_text(&self, text: &str, source: &str) -> Result<i64, String> {
        let preview = preview_of(text);
        self.conn
            .execute(
                "INSERT INTO items(kind, body, preview, source, created_at, meta) VALUES('text', ?1, ?2, ?3, ?4, '{}')",
                params![text, preview, source, now_ms()],
            )
            .map_err(|e| format!("写入中转站失败：{e}"))?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn insert_image_png(&self, png: &[u8], w: u32, h: u32, source: &str) -> Result<i64, String> {
        self.conn
            .execute(
                "INSERT INTO items(kind, preview, source, created_at, meta) VALUES('image', '一张图片', ?1, ?2, '{}')",
                params![source, now_ms()],
            )
            .map_err(|e| format!("写入中转站失败：{e}"))?;
        let id = self.conn.last_insert_rowid();
        let file = format!("{id}.png");
        let path = self.files_dir().join(&file);
        // 写盘失败（或后续元数据更新失败）时回滚：删掉已插入的 DB 行与可能写出的半成品文件，
        // 不留一条没有副本、也没有元数据的悬空图片条目。
        let rollback = |conn: &Connection, id: i64, path: &Path| {
            let _ = std::fs::remove_file(path);
            let _ = conn.execute("DELETE FROM items WHERE id = ?1", params![id]);
        };
        if let Err(e) = std::fs::write(&path, png) {
            rollback(&self.conn, id, &path);
            return Err(format!("保存图片副本失败：{e}"));
        }
        let meta = json!({ "image": { "file": file, "w": w, "h": h } }).to_string();
        if let Err(e) = self.conn.execute("UPDATE items SET meta = ?1 WHERE id = ?2", params![meta, id]) {
            rollback(&self.conn, id, &path);
            return Err(format!("更新图片条目失败：{e}"));
        }
        Ok(id)
    }
}

/// 锁外预复制出来的单个文件副本（尚未写入 DB 行）
pub struct PreparedFile {
    pub name: String,
    pub stored: String,
    pub size: u64,
    pub orig: String,
    pub dst: PathBuf,
}

/// 一批待落库的文件副本 + 被跳过的原因说明
#[derive(Default)]
pub struct PreparedFiles {
    pub entries: Vec<PreparedFile>,
    /// 每个被跳过的文件都记一条人类可读原因（超限 / 不存在 / 复制失败…），不静默吞掉
    pub skipped: Vec<String>,
}

impl PreparedFiles {
    /// 落库失败时清理已经复制出来的副本，避免留下孤儿文件
    pub fn cleanup(&self) {
        for e in &self.entries {
            let _ = std::fs::remove_file(&e.dst);
        }
    }
}

/// 单个文件副本的大小上限（50 MiB）：超过就跳过并提示，避免占着全局锁硬拷贝大文件。
pub const MAX_COPY_FILE_BYTES: u64 = 50 * 1024 * 1024;
/// 一次最多收录的文件数
const MAX_COPY_FILES: usize = 20;

/// 锁外阶段：校验大小上限并把文件复制进 `files_dir`。不碰 DB，也不占全局锁。
pub fn prepare_files_in(files_dir: &Path, paths: &[String]) -> PreparedFiles {
    let mut out = PreparedFiles::default();
    let token = format!("{}_{}", now_ms(), std::process::id());
    let mut idx = 0usize;
    for p in paths {
        if out.entries.len() >= MAX_COPY_FILES {
            out.skipped
                .push(format!("其余文件超出单次最多收录 {MAX_COPY_FILES} 个的限制"));
            break;
        }
        idx += 1;
        let src = Path::new(p);
        let name = src
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| format!("file{idx}"));
        if !src.is_file() {
            out.skipped.push(format!("{name}：不是文件或路径不存在"));
            continue;
        }
        let size = match std::fs::metadata(src) {
            Ok(m) => m.len(),
            Err(e) => {
                out.skipped.push(format!("{name}：读不到文件信息（{e}）"));
                continue;
            }
        };
        if size > MAX_COPY_FILE_BYTES {
            out.skipped.push(format!(
                "{name}：{:.1} MB，超过单个文件上限 {} MB",
                size as f64 / 1_048_576.0,
                MAX_COPY_FILE_BYTES / 1_048_576
            ));
            continue;
        }
        let stored = format!("{token}_{idx}_{}", safe_name(&name));
        let dst = files_dir.join(&stored);
        match std::fs::copy(src, &dst) {
            Ok(copied) => out.entries.push(PreparedFile {
                name,
                stored,
                size: copied,
                orig: p.clone(),
                dst,
            }),
            Err(e) => out.skipped.push(format!("{name}：复制失败（{e}）")),
        }
    }
    out
}

impl StashStore {
    /// 锁内阶段：把锁外已复制好的副本登记成一条「文件」条目（只写 DB，不做文件拷贝）。
    pub fn commit_files(&self, prep: &PreparedFiles, source: &str) -> Result<i64, String> {
        if prep.entries.is_empty() {
            return Err("没有可存入的文件".into());
        }
        self.conn
            .execute(
                "INSERT INTO items(kind, preview, source, created_at, meta) VALUES('files', '文件', ?1, ?2, '{}')",
                params![source, now_ms()],
            )
            .map_err(|e| format!("写入中转站失败：{e}"))?;
        let id = self.conn.last_insert_rowid();
        let names: Vec<String> = prep.entries.iter().map(|e| e.name.clone()).collect();
        let metas: Vec<Value> = prep
            .entries
            .iter()
            .map(|e| {
                json!({
                    "name": e.name,
                    "stored": e.stored,
                    "size": e.size,
                    "orig": e.orig,
                })
            })
            .collect();
        let preview = if names.len() > 1 {
            format!("{} 等 {} 个文件", names[0], names.len())
        } else {
            names[0].clone()
        };
        let meta = json!({ "files": metas }).to_string();
        if let Err(e) = self.conn.execute(
            "UPDATE items SET preview = ?1, meta = ?2 WHERE id = ?3",
            params![preview, meta, id],
        ) {
            let _ = self.conn.execute("DELETE FROM items WHERE id = ?1", params![id]);
            return Err(format!("更新文件条目失败：{e}"));
        }
        Ok(id)
    }

    /// 把一批路径存成中转站里的一个「文件」条目（副本进 stash\files）。
    /// 直接调用时在该方法内部完成复制；命令层请用 `insert_into`（复制在全局锁外完成）。
    pub fn insert_files(&self, paths: &[String], source: &str) -> Result<i64, String> {
        let prep = prepare_files_in(&self.files_dir(), paths);
        if prep.entries.is_empty() {
            let why = if prep.skipped.is_empty() {
                "没有可存入的文件（文件夹或路径不存在）".to_string()
            } else {
                format!("没有可存入的文件（{}）", prep.skipped.join("；"))
            };
            return Err(why);
        }
        match self.commit_files(&prep, source) {
            Ok(id) => Ok(id),
            Err(e) => {
                prep.cleanup();
                Err(e)
            }
        }
    }

    // ── 读取 ───────────────────────────────────────────────

    fn row_to_json(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
        let id: i64 = r.get(0)?;
        let kind: String = r.get(1)?;
        let preview: String = r.get(2)?;
        let source: String = r.get(3)?;
        let created_at: i64 = r.get(4)?;
        let pinned: i64 = r.get(5)?;
        let meta: String = r.get(6)?;
        let ocr: String = r.get(7)?;
        let chars: usize = r.get::<_, Option<i64>>(8)?.unwrap_or(0) as usize;
        let (files, image) = parse_meta(&meta);
        let size: u64 = files.iter().map(|f| f.size).sum();
        let image_file = image.as_ref().map(|im| im.file.clone());
        Ok(json!({
            "id": id,
            "kind": kind,
            "preview": preview,
            "source": source,
            "at": created_at,
            "ago": ago_text(created_at),
            "pinned": pinned != 0,
            "chars": chars,
            "files": files.len(),
            "file_names": files.iter().map(|f| f.name.clone()).collect::<Vec<_>>(),
            "size": size,
            "image": image.as_ref().map(|im| json!({ "w": im.w, "h": im.h })),
            "has_thumb": image_file.is_some(),
            "ocr": if ocr.is_empty() { Value::Null } else { Value::String(ocr) },
        }))
    }

    pub fn list(&self, limit: usize, query: &str) -> Vec<Value> {
        let q = query.trim();
        let like = format!("%{}%", q);
        let mut stmt = match self.conn.prepare(
            "SELECT id, kind, preview, source, created_at, pinned, meta, ocr, length(body)
             FROM items
             WHERE ?1 = '' OR preview LIKE ?2 OR body LIKE ?2 OR ocr LIKE ?2 OR source LIKE ?2
             ORDER BY pinned DESC, created_at DESC, id DESC
             LIMIT ?3",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let rows = stmt.query_map(params![q, like, limit as i64], Self::row_to_json);
        rows.map(|it| it.flatten().collect()).unwrap_or_default()
    }

    pub fn count(&self) -> (usize, usize) {
        let total: i64 = self
            .conn
            .query_row("SELECT count(*) FROM items", [], |r| r.get(0))
            .unwrap_or(0);
        let pinned: i64 = self
            .conn
            .query_row("SELECT count(*) FROM items WHERE pinned != 0", [], |r| r.get(0))
            .unwrap_or(0);
        (total as usize, pinned as usize)
    }

    pub fn get(&self, id: i64) -> Option<Value> {
        self.conn
            .query_row(
                "SELECT id, kind, body, preview, source, created_at, pinned, meta, ocr FROM items WHERE id = ?1",
                params![id],
                |r| {
                    let body: String = r.get(2)?;
                    let kind: String = r.get(1)?;
                    let meta: String = r.get(7)?;
                    let ocr: String = r.get(8)?;
                    let (files, image) = parse_meta(&meta);
                    Ok(json!({
                        "id": r.get::<_, i64>(0)?,
                        "kind": kind,
                        "body": body,
                        "preview": r.get::<_, String>(3)?,
                        "source": r.get::<_, String>(4)?,
                        "at": r.get::<_, i64>(5)?,
                        "pinned": r.get::<_, i64>(6)? != 0,
                        "files": files.iter().map(|f| json!({"name": f.name, "stored": f.stored, "orig": f.orig})).collect::<Vec<_>>(),
                        "image": image.map(|im| json!({"file": im.file, "w": im.w, "h": im.h})),
                        "ocr": ocr,
                    }))
                },
            )
            .optional()
            .ok()
            .flatten()
    }

    /// 某条图片条目的 PNG 绝对路径
    pub fn image_path(&self, id: i64) -> Option<PathBuf> {
        let v = self.get(id)?;
        let file = v["image"]["file"].as_str()?.to_string();
        if file.is_empty() || file.contains("..") || file.contains('/') || file.contains('\\') {
            return None;
        }
        Some(self.files_dir().join(file))
    }

    /// 文件条目的副本路径列表
    pub fn stored_files(&self, id: i64) -> Vec<PathBuf> {
        let Some(v) = self.get(id) else {
            return Vec::new();
        };
        v["files"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|f| f["stored"].as_str())
                    .filter(|s| !s.is_empty() && !s.contains("..") && !s.contains('/') && !s.contains('\\'))
                    .map(|s| self.files_dir().join(s))
                    .filter(|p| p.is_file())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// 给中转站浮层 / 搜索用：按 query 过滤（最多 limit 条）
    pub fn find(&self, q: &str, limit: usize) -> Vec<Value> {
        self.list(limit, q)
    }

    // ── 修改 ───────────────────────────────────────────────

    pub fn set_pinned(&self, id: i64, pinned: bool) -> Result<(), String> {
        let n = self
            .conn
            .execute("UPDATE items SET pinned = ?1 WHERE id = ?2", params![pinned as i64, id])
            .map_err(|e| format!("改钉住状态失败：{e}"))?;
        if n == 0 {
            return Err("这条已经不在了".into());
        }
        Ok(())
    }

    fn remove_files_of(&self, id: i64) {
        if let Some(v) = self.get(id) {
            if let Some(f) = v["image"]["file"].as_str() {
                if safe_stored_name(f) {
                    let _ = std::fs::remove_file(self.files_dir().join(f));
                }
            }
            if let Some(arr) = v["files"].as_array() {
                for f in arr {
                    if let Some(s) = f["stored"].as_str() {
                        if safe_stored_name(s) {
                            let _ = std::fs::remove_file(self.files_dir().join(s));
                        }
                    }
                }
            }
        }
    }

    pub fn delete(&self, id: i64) -> Result<(), String> {
        self.remove_files_of(id);
        self.conn
            .execute("DELETE FROM items WHERE id = ?1", params![id])
            .map_err(|e| format!("删除失败：{e}"))?;
        Ok(())
    }

    /// 清空：`keep_pinned` = 保留钉住的
    pub fn clear(&self, keep_pinned: bool) -> Result<usize, String> {
        let ids: Vec<i64> = {
            let sql = if keep_pinned {
                "SELECT id FROM items WHERE pinned = 0"
            } else {
                "SELECT id FROM items"
            };
            let mut stmt = self.conn.prepare(sql).map_err(|e| e.to_string())?;
            let rows = stmt.query_map([], |r| r.get::<_, i64>(0)).map_err(|e| e.to_string())?;
            rows.flatten().collect()
        };
        for id in &ids {
            self.remove_files_of(*id);
        }
        if keep_pinned {
            self.conn
                .execute("DELETE FROM items WHERE pinned = 0", [])
                .map_err(|e| format!("清空失败：{e}"))?;
        } else {
            self.conn
                .execute("DELETE FROM items", [])
                .map_err(|e| format!("清空失败：{e}"))?;
        }
        Ok(ids.len())
    }

    /// 一条条目在磁盘上占用的字节数：文本按 UTF-8 字节，图片 / 文件按副本文件大小（meta 里记的 size）。
    fn entry_size(kind: &str, body: &str, meta: &str, dir: &Path) -> u64 {
        if kind == "text" {
            return body.len() as u64;
        }
        let Ok(v) = serde_json::from_str::<Value>(meta) else {
            return 0;
        };
        let mut size: u64 = 0;
        if let Some(arr) = v["files"].as_array() {
            for f in arr {
                size += f["size"].as_u64().unwrap_or(0);
            }
        }
        if let Some(file) = v["image"]["file"].as_str() {
            if safe_stored_name(file) {
                if let Ok(m) = std::fs::metadata(dir.join("files").join(file)) {
                    size += m.len();
                }
            }
        }
        size
    }

    /// 总占用超限时，从最旧的非钉住条目开始删（连同磁盘副本），直到不超限。返回删掉的条数。
    pub fn enforce_quota(&self, max_bytes: u64) -> usize {
        if max_bytes == 0 {
            return 0;
        }
        let mut stmt = match self.conn.prepare(
            "SELECT id, kind, body, meta FROM items WHERE pinned = 0 ORDER BY created_at ASC, id ASC",
        ) {
            Ok(s) => s,
            Err(_) => return 0,
        };
        let rows: Vec<(i64, String, String, String)> = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })
            .map(|it| it.flatten().collect())
            .unwrap_or_default();

        let mut sized: Vec<(i64, u64)> = Vec::new();
        let mut total: u64 = 0;
        for (id, kind, body, meta) in &rows {
            let size = Self::entry_size(kind, body, meta, &self.dir);
            total += size;
            sized.push((*id, size));
        }

        let mut removed = 0usize;
        for (id, size) in sized {
            if total <= max_bytes {
                break;
            }
            if self.delete(id).is_ok() {
                total = total.saturating_sub(size);
                removed += 1;
            }
        }
        removed
    }

    /// 保留策略：钉住的不动；非钉住的按条数 / 天数清理
    pub fn prune(&self, max_items: u32, max_days: u32) {
        let cutoff = now_ms() - (max_days.max(1) as i64) * 86_400_000;
        let mut ids: Vec<i64> = Vec::new();
        {
            // 超过 max_days 的
            if let Ok(mut stmt) = self
                .conn
                .prepare("SELECT id FROM items WHERE pinned = 0 AND created_at < ?1")
            {
                if let Ok(rows) = stmt.query_map(params![cutoff], |r| r.get::<_, i64>(0)) {
                    ids.extend(rows.flatten());
                }
            }
            // 剩余的非钉住条目里，超出 max_items 的（按时间倒序）
            let max = max_items.max(1) as i64;
            if let Ok(mut stmt) = self.conn.prepare(
                "SELECT id FROM items WHERE pinned = 0 ORDER BY created_at DESC, id DESC LIMIT -1 OFFSET ?1",
            ) {
                if let Ok(rows) = stmt.query_map(params![max], |r| r.get::<_, i64>(0)) {
                    ids.extend(rows.flatten());
                }
            }
        }
        ids.sort_unstable();
        ids.dedup();
        for id in ids {
            let _ = self.delete(id);
        }
    }

    // ── 截图 OCR 文本索引（给本地搜索搜）────────────────────

    pub fn shot_ocr_put(&self, name: &str, text: &str) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO shot_ocr(name, text, at) VALUES(?1, ?2, ?3)
                 ON CONFLICT(name) DO UPDATE SET text = excluded.text, at = excluded.at",
                params![name, text, now_ms()],
            )
            .map_err(|e| format!("存截图文字失败：{e}"))?;
        Ok(())
    }

    pub fn shot_ocr_get(&self, name: &str) -> Option<String> {
        self.conn
            .query_row("SELECT text FROM shot_ocr WHERE name = ?1", params![name], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
    }

    pub fn shot_ocr_find(&self, q: &str, limit: usize) -> Vec<Value> {
        let q = q.trim();
        if q.is_empty() {
            return Vec::new();
        }
        let like = format!("%{}%", q);
        let mut out = Vec::new();
        if let Ok(mut stmt) = self.conn.prepare(
            "SELECT name, text, at FROM shot_ocr WHERE text LIKE ?1 ORDER BY at DESC LIMIT ?2",
        ) {
            if let Ok(rows) = stmt.query_map(params![like, limit as i64], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
            }) {
                for (name, text, at) in rows.flatten() {
                    let full = paths::shots_dir().join(&name);
                    if !full.is_file() {
                        continue;
                    }
                    out.push(json!({
                        "name": name,
                        "text": preview_of(&text),
                        "at": at,
                        "path": full.display().to_string(),
                    }));
                }
            }
        }
        out
    }
}

/// 命令层：经全局唯一连接（单写者）执行一次存取。
pub fn with_store<T>(f: impl FnOnce(&StashStore) -> Result<T, String>) -> Result<T, String> {
    let store = global_store().as_ref().map_err(|e| e.clone())?;
    let g = store.lock().map_err(|e| format!("中转站锁坏了：{e}"))?;
    f(&g)
}

// ── 用例门面（R3）：命令层不再直接拿 with_store 闭包拼行数据，改调这里的门面。──

/// 取一条的纯文本：文字取正文，图片取已识别出的 OCR 文字。
pub fn plain_text(id: i64) -> Result<String, String> {
    with_store(|s| {
        let v = s.get(id).ok_or_else(|| "这条已经不在了".to_string())?;
        match v["kind"].as_str().unwrap_or("") {
            "text" => Ok(v["body"].as_str().unwrap_or("").to_string()),
            "image" => {
                let ocr = v["ocr"].as_str().unwrap_or("").trim().to_string();
                if ocr.is_empty() {
                    Err("这张图还没识别文字：先点「识图」".to_string())
                } else {
                    Ok(ocr)
                }
            }
            _ => Err("文件条目没有纯文本可复制".to_string()),
        }
    })
}

/// 文件条目在本机的副本路径列表（前端据此生成可拖出的 URL）。
pub fn stored_file_paths(id: i64) -> Result<Vec<String>, String> {
    with_store(|s| {
        Ok(s.stored_files(id)
            .into_iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect())
    })
}

/// 钉住 / 取消钉住一条。
pub fn pin(id: i64, pinned: bool) -> Result<(), String> {
    with_store(|s| s.set_pinned(id, pinned))
}

/// 删除一条（连同文件副本）。
pub fn remove(id: i64) -> Result<(), String> {
    with_store(|s| s.delete(id))
}

/// 清空；返回清掉的条数。
pub fn clear_all(keep_pinned: bool) -> Result<usize, String> {
    with_store(|s| s.clear(keep_pinned))
}

/// 把一批路径存成中转站的一个文件条目（命令层入口）。
/// 文件复制（可能很大/很慢）在全局锁之外完成，锁内只做 DB 登记；超限与失败的文件逐个给出原因。
pub fn insert_into(paths: &[String], source: &str) -> Result<String, String> {
    let files_dir = with_store(|s| Ok(s.files_dir()))?;
    let prep = prepare_files_in(&files_dir, paths);
    let skipped_note = if prep.skipped.is_empty() {
        String::new()
    } else {
        format!("；已跳过 {} 个：{}", prep.skipped.len(), prep.skipped.join("；"))
    };
    if prep.entries.is_empty() {
        return Err(if prep.skipped.is_empty() {
            "没有可存入的文件（文件夹或路径不存在）".to_string()
        } else {
            format!("没有存入任何文件（{}）", prep.skipped.join("；"))
        });
    }
    let n = prep.entries.len();
    match with_store(|s| s.commit_files(&prep, source)) {
        Ok(id) => {
            // 收录后按总存储上限清理（钉住的不动）；上限来自全局配置
            let limit = crate::host::config_snapshot()
                .map(|c| (c.stash.max_storage_gb.max(1) as u64) * 1024 * 1024 * 1024)
                .unwrap_or(0);
            enforce_storage_quota(limit);
            Ok(format!("已存入中转站（条目 #{id}，{n} 个文件）{skipped_note}"))
        }
        Err(e) => {
            prep.cleanup();
            Err(format!("{e}{skipped_note}"))
        }
    }
}

/// 按保留策略清理（钉住的不动）；失败仅记日志，不打扰命令调用方。
pub fn prune_limits(max_items: u32, max_days: u32) {
    if let Err(e) = with_store(|s| {
        s.prune(max_items, max_days);
        Ok(())
    }) {
        crate::host::log_line(&format!("[stash] 清理旧条目失败：{e}"));
    }
}

/// 按总存储上限清理：超限时从最旧的非钉住条目开始删（连同磁盘副本）。返回删掉的条数。
/// `max_bytes` 由调用方按 `stash.max_storage_gb * 1024^3` 换算；0 表示不限制。
pub fn enforce_storage_quota(max_bytes: u64) -> usize {
    match with_store(|s| Ok(s.enforce_quota(max_bytes))) {
        Ok(n) => n,
        Err(e) => {
            crate::host::log_line(&format!("[stash] 存储上限清理失败：{e}"));
            0
        }
    }
}

/// 某条图片条目的缩略图 data URL（120px）。
pub fn thumb_url(id: i64) -> Result<String, String> {
    with_store(|s| {
        let path = s.image_path(id).ok_or_else(|| "图片副本不在了".to_string())?;
        crate::engine::shot::thumb_data_url(&path, 120)
    })
}

/// 中转站条目搜索（最多 limit 条）。
pub fn search_find(q: &str, limit: usize) -> Result<Vec<Value>, String> {
    with_store(|s| Ok(s.find(q, limit)))
}

impl StashStore {
    pub fn set_ocr(&self, id: i64, text: &str) -> Result<(), String> {
        self.conn
            .execute("UPDATE items SET ocr = ?1 WHERE id = ?2", params![text, id])
            .map_err(|e| format!("存识别文字失败：{e}"))?;
        Ok(())
    }
}

/// 对某条图片条目做 OCR（Windows.Media.Ocr），结果写回条目并返回
pub fn ocr_item(id: i64) -> Result<String, String> {
    let path = with_store(|store| {
        let item = store.get(id).ok_or_else(|| "这条已经不在了".to_string())?;
        if item["kind"] != "image" {
            return Err("只有图片条目能识别文字".into());
        }
        store.image_path(id).ok_or_else(|| "图片副本不在了".to_string())
    })?;
    let text = crate::engine::ocr::recognize_file(&path)?;
    with_store(|store| store.set_ocr(id, &text))?;
    Ok(text)
}

/// 用系统默认程序打开某条图片条目（看大图）
pub fn open_image(id: i64) -> Result<String, String> {
    let path = with_store(|store| {
        store.image_path(id).ok_or_else(|| "图片副本不在了".to_string())
    })?;
    if !path.is_file() {
        return Err("图片副本不在了".into());
    }
    crate::modules::clip::open_path(&path)
}

/// 把一张截图（shots 目录里的文件名）另存进中转站
pub fn add_shot(name: &str) -> Result<i64, String> {
    if name.is_empty() || name.contains("..") || name.contains('/') || name.contains('\\') {
        return Err("文件名不合法".into());
    }
    let path = paths::shots_dir().join(name);
    let bytes = std::fs::read(&path).map_err(|_| "这张截图已经不在了".to_string())?;
    let (_, w, h) = crate::engine::shot::png_to_rgba(&bytes)?;
    with_store(|store| store.insert_image_png(&bytes, w, h, "截图"))
}

/// 截图 OCR 的结果存进索引（供本地搜索用）；返回识别文字
pub fn ocr_shot(name: &str) -> Result<String, String> {
    if name.is_empty() || name.contains("..") || name.contains('/') || name.contains('\\') {
        return Err("文件名不合法".into());
    }
    let path = paths::shots_dir().join(name);
    let text = crate::engine::ocr::recognize_file(&path)?;
    with_store(|store| store.shot_ocr_put(name, &text))?;
    Ok(text)
}

/// 后台线程里给刚截的图跑一次 OCR（失败就算了，不打扰）
pub fn ocr_shot_quiet(name: String) {
    if let Ok(path) = {
        let p = paths::shots_dir().join(&name);
        if p.is_file() {
            Ok(p)
        } else {
            Err(())
        }
    } {
        if let Ok(text) = crate::engine::ocr::recognize_file(&path) {
            let _ = with_store(|store| store.shot_ocr_put(&name, &text));
        }
    }
}

/// 打开/前置中转站浮层（Alt+V）：列表 + 搜索 + 数字键取前 9 条
pub fn open(app: &tauri::AppHandle) -> Result<(), String> {
    use tauri::{Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

    if let Some(win) = app.get_webview_window("stash") {
        win.show().map_err(|e| e.to_string())?;
        let _ = win.set_focus();
        let _ = win.emit("atoll://stash-refresh", ());
        return Ok(());
    }

    let win = WebviewWindowBuilder::new(app, "stash", WebviewUrl::App("stash.html".into()))
        .title("Atoll 中转站")
        .inner_size(760.0, 500.0)
        .min_inner_size(560.0, 320.0)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(true)
        .visible(false)
        .focused(true)
        .build()
        .map_err(|e| format!("建中转站浮层失败：{e}"))?;

    if let Ok(Some(mon)) = win.primary_monitor() {
        let scale = mon.scale_factor();
        let size = mon.size().to_logical::<f64>(scale);
        let pos = mon.position().to_logical::<f64>(scale);
        let w = 760.0_f64.min(size.width - 40.0);
        let x = pos.x + (size.width - w) / 2.0;
        let _ = win.set_position(tauri::LogicalPosition::new(x, pos.y + 120.0));
    }

    win.show().map_err(|e| e.to_string())?;
    let _ = win.set_focus();
    Ok(())
}

pub fn close(app: &tauri::AppHandle) {
    use tauri::Manager;
    if let Some(win) = app.get_webview_window("stash") {
        let _ = win.hide();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("atoll_stash_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn text_items_round_trip_and_search() {
        let dir = temp_dir("text");
        let s = StashStore::open_in(&dir).unwrap();
        let id = s.insert_text("第一行\n第二行 hello", "notepad").unwrap();
        let list = s.list(10, "");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["id"], id);
        assert_eq!(list[0]["preview"], "第一行 第二行 hello");
        assert_eq!(list[0]["source"], "notepad");
        assert_eq!(s.find("HELLO", 10).len(), 1);
        assert_eq!(s.find("不存在的词", 10).len(), 0);
        let got = s.get(id).unwrap();
        assert_eq!(got["body"], "第一行\n第二行 hello");
    }

    #[test]
    fn pin_survives_prune_and_clear() {
        let dir = temp_dir("pin");
        let s = StashStore::open_in(&dir).unwrap();
        let a = s.insert_text("老条目", "").unwrap();
        let b = s.insert_text("新条目", "").unwrap();
        let c = s.insert_text("最新条目", "").unwrap();
        s.set_pinned(a, true).unwrap();
        s.prune(1, 30);
        let mut ids: Vec<i64> = s.list(10, "").iter().filter_map(|v| v["id"].as_i64()).collect();
        ids.sort();
        assert_eq!(ids, vec![a, c], "钉住的老条目留着；未钉住只留最新的 1 条，b 被挤掉");
        let _ = b;
        s.clear(true).unwrap();
        assert_eq!(s.count().0, 1);
        s.clear(false).unwrap();
        assert_eq!(s.count().0, 0);
    }

    #[test]
    fn prunes_old_items_by_days() {
        let dir = temp_dir("days");
        let s = StashStore::open_in(&dir).unwrap();
        let id = s.insert_text("很久以前", "").unwrap();
        s.conn
            .execute("UPDATE items SET created_at = ?1 WHERE id = ?2", params![now_ms() - 40 * 86_400_000i64, id])
            .unwrap();
        s.prune(200, 30);
        assert_eq!(s.count().0, 0);
    }

    #[test]
    fn files_are_copied_and_survive_original_delete() {
        let dir = temp_dir("files");
        let src_dir = temp_dir("files_src");
        let f = src_dir.join("报告.txt");
        std::fs::write(&f, b"hello stash").unwrap();
        let s = StashStore::open_in(&dir).unwrap();
        let id = s.insert_files(&[f.display().to_string()], "explorer").unwrap();
        std::fs::remove_file(&f).unwrap();
        let stored = s.stored_files(id);
        assert_eq!(stored.len(), 1);
        assert_eq!(std::fs::read(&stored[0]).unwrap(), b"hello stash");
        assert_eq!(s.get(id).unwrap()["preview"], "报告.txt");
    }

    #[test]
    fn image_item_saves_png_copy() {
        let dir = temp_dir("img");
        let s = StashStore::open_in(&dir).unwrap();
        let png = [137u8, 80, 78, 71, 1, 2, 3];
        let id = s.insert_image_png(&png, 10, 20, "screen").unwrap();
        let p = s.image_path(id).unwrap();
        assert_eq!(std::fs::read(p).unwrap(), png);
        let v = s.get(id).unwrap();
        assert_eq!(v["image"]["w"], 10);
    }

    #[test]
    fn insert_image_png_rolls_back_db_row_on_write_failure() {
        let dir = temp_dir("img_fail");
        let s = StashStore::open_in(&dir).unwrap();
        // 用普通文件挡住 files 目录：写图片副本必然失败（模拟磁盘/权限故障）。
        let files_dir = dir.join("files");
        std::fs::remove_dir_all(&files_dir).unwrap();
        std::fs::write(&files_dir, b"blocked").unwrap();

        let png = [137u8, 80, 78, 71, 1, 2, 3];
        let res = s.insert_image_png(&png, 10, 20, "screen");
        assert!(res.is_err());
        assert_eq!(s.count().0, 0, "写盘失败时 DB 行必须回滚删除");
        assert!(s.list(10, "").is_empty());
    }

    #[test]
    fn remove_files_of_rejects_traversal_names() {
        let dir = temp_dir("unsafe");
        let s = StashStore::open_in(&dir).unwrap();
        let id = s.insert_text("占位条目", "").unwrap();
        let evil_meta = json!({
            "files": [{"name": "evil", "stored": "../../evil.txt", "size": 1, "orig": "/x"}],
            "image": { "file": "../../evil.png", "w": 1, "h": 1 }
        })
        .to_string();
        s.conn
            .execute("UPDATE items SET meta = ?1 WHERE id = ?2", params![evil_meta, id])
            .unwrap();
        // 删除不应逃逸出 files 目录，也不应 panic
        s.delete(id).unwrap();
        assert_eq!(s.count().0, 0);
        assert!(!dir.join("evil.txt").exists());
        assert!(!dir.join("evil.png").exists());
        assert!(!dir.join("files").join("evil.txt").exists());
    }

    #[test]
    fn stored_name_safety_checks_traversal() {
        assert!(safe_stored_name("1_报告.txt"));
        assert!(!safe_stored_name(""));
        assert!(!safe_stored_name("../x"));
        assert!(!safe_stored_name("a/b"));
        assert!(!safe_stored_name("a\\b"));
        assert!(!safe_stored_name(".."));
    }

    #[test]
    fn shot_ocr_is_searchable() {
        let dir = temp_dir("ocr");
        let s = StashStore::open_in(&dir).unwrap();
        s.shot_ocr_put("a.png", "今天下午三点开会").unwrap();
        assert_eq!(s.shot_ocr_get("a.png").unwrap(), "今天下午三点开会");
        // 文件不在 shots 目录时搜索会跳过（避免返回点不开的结果）
        assert!(s.shot_ocr_find("开会", 5).is_empty());
    }

    #[test]
    fn oversized_file_is_skipped_with_reason_and_others_still_stored() {
        let dir = temp_dir("oversize");
        let src_dir = temp_dir("oversize_src");
        let small = src_dir.join("small.txt");
        std::fs::write(&small, b"ok").unwrap();
        let big = src_dir.join("big.bin");
        // 稀疏文件：只改长度不真写 50MB 数据，够触发上限判断
        let f = std::fs::File::create(&big).unwrap();
        f.set_len(MAX_COPY_FILE_BYTES + 1).unwrap();
        drop(f);

        let s = StashStore::open_in(&dir).unwrap();
        let prep = prepare_files_in(&s.files_dir(), &[big.display().to_string(), small.display().to_string()]);
        assert_eq!(prep.entries.len(), 1, "超限文件应被跳过，小文件正常收录");
        assert_eq!(prep.entries[0].name, "small.txt");
        assert_eq!(prep.skipped.len(), 1, "超限文件必须给出跳过原因，不能静默吞掉");
        assert!(
            prep.skipped[0].contains("big.bin") && prep.skipped[0].contains("上限"),
            "跳过原因应可读：{:?}",
            prep.skipped
        );
        let id = s.commit_files(&prep, "test").unwrap();
        assert_eq!(s.stored_files(id).len(), 1);

        // 全部超限：返回 Err 且明确带出原因，不静默成功
        let err = s.insert_files(&[big.display().to_string()], "test").unwrap_err();
        assert!(err.contains("上限"), "错误文案应包含超限原因：{err}");

        // 部分失败（不存在路径 + 正常文件）也要给出原因
        let missing = src_dir.join("missing.txt");
        let prep2 = prepare_files_in(&s.files_dir(), &[missing.display().to_string(), small.display().to_string()]);
        assert_eq!(prep2.entries.len(), 1);
        assert_eq!(prep2.skipped.len(), 1);
        assert!(prep2.skipped[0].contains("missing.txt"));
        prep2.cleanup();
        assert!(!prep2.entries[0].dst.exists(), "清理后不应留下孤儿副本");

        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&src_dir);
    }

    #[test]
    fn concurrent_inserts_all_persist_under_single_writer() {
        use std::sync::Arc;
        let dir = temp_dir("concurrent");
        // 与全局单写者同构：一把 Mutex 护着一个连接，并发写串行化。
        let store = Arc::new(Mutex::new(StashStore::open_in(&dir).unwrap()));
        const N: usize = 20;
        let mut handles = Vec::new();
        for i in 0..N {
            let s = store.clone();
            handles.push(std::thread::spawn(move || {
                let g = s.lock().unwrap();
                g.insert_text(&format!("并发条目 {i}"), "concurrency").unwrap();
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        let g = store.lock().unwrap();
        let list = g.list(100, "并发条目");
        assert_eq!(list.len(), N, "并发插入必须全部落库");
    }
}