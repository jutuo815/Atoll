// Claude Code / Codex：jsonl usage 字段（增量缓存 + 5h Billing Block）。

use super::*;

// ── Claude Code / Codex：jsonl usage 字段（增量缓存 + 5h Billing Block）─────

#[derive(Clone, Debug)]
struct UsageRec {
    ms: i64,
    input: u64,
    output: u64,
    reasoning: u64,
    cache_read: u64,
    cache_write: u64,
    cost: f64,
}

type JsonlCache = Mutex<HashMap<PathBuf, (u64, i64, Vec<UsageRec>)>>;

fn jsonl_cache() -> &'static JsonlCache {
    static C: OnceLock<JsonlCache> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

fn usage_record(v: &Value, fallback_ms: i64) -> Option<UsageRec> {
    let usage = v
        .pointer("/message/usage")
        .or_else(|| v.get("usage"))
        .or_else(|| v.pointer("/payload/info/last_token_usage"))
        .or_else(|| v.pointer("/payload/info/total_token_usage"))?;
    let n = |k: &str| usage.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0).max(0.0) as u64;
    let input = n("input_tokens");
    let output = n("output_tokens");
    let reasoning = n("reasoning_output_tokens") + n("reasoning_tokens");
    let cache_read = n("cache_read_input_tokens") + n("cached_input_tokens");
    let cache_write = n("cache_creation_input_tokens");
    if input + output + reasoning + cache_read + cache_write == 0 {
        return None;
    }
    let model = v
        .pointer("/message/model")
        .or_else(|| v.get("model"))
        .or_else(|| v.pointer("/payload/model"))
        .and_then(|x| x.as_str())
        .unwrap_or("");
    let cost = v
        .get("costUSD")
        .and_then(|x| x.as_f64())
        .unwrap_or_else(|| {
            pricing::estimate_cost_usd(model, input, output + reasoning, cache_read, cache_write)
        });
    let ts = v
        .pointer("/message/timestamp")
        .and_then(|x| x.as_str())
        .or_else(|| v.get("timestamp").and_then(|x| x.as_str()))
        .and_then(parse_ts_ms)
        .unwrap_or(fallback_ms);
    Some(UsageRec {
        ms: ts,
        input,
        output,
        reasoning,
        cache_read,
        cache_write,
        cost,
    })
}

fn scan_jsonl_file(p: &Path, st: &mut LocalStats, block_earliest: &mut Option<i64>) {
    let Ok(meta) = p.metadata() else { return };
    let len = meta.len();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    // 7 天前未修改的旧日志直接跳过，不打开文件
    if mtime > 0 && !in_week(mtime) {
        return;
    }

    let cached = jsonl_cache()
        .lock()
        .ok()
        .and_then(|g| {
            g.get(p)
                .filter(|(cl, cm, _)| *cl == len && *cm == mtime)
                .map(|(_, _, recs)| recs.clone())
        });

    let recs = match cached {
        Some(r) => r,
        None => {
            let Ok(text) = std::fs::read_to_string(p) else { return };
            let mut parsed = Vec::new();
            for line in text.lines() {
                let l = line.trim();
                if l.is_empty() || !l.starts_with('{') {
                    continue;
                }
                if let Ok(v) = serde_json::from_str::<Value>(l) {
                    if let Some(rec) = usage_record(&v, mtime) {
                        parsed.push(rec);
                    }
                }
            }
            if let Ok(mut g) = jsonl_cache().lock() {
                if g.len() > 512 {
                    g.clear();
                }
                g.insert(p.to_path_buf(), (len, mtime, parsed.clone()));
            }
            parsed
        }
    };

    for rec in recs {
        let tokens = rec.input + rec.output + rec.reasoning + rec.cache_read + rec.cache_write;
        if in_today(rec.ms) {
            st.today_tokens += tokens;
            st.today_input += rec.input;
            st.today_output += rec.output;
            st.today_reasoning += rec.reasoning;
            st.today_cache_read += rec.cache_read;
            st.today_cache_write += rec.cache_write;
            st.today_cost += rec.cost;
            st.today_msgs += 1;
        }
        if in_week(rec.ms) {
            st.week_msgs += 1;
            st.week_tokens += tokens;
            st.week_cost += rec.cost;
        }
        if in_5h_block(rec.ms) {
            st.block_tokens += tokens;
            st.block_cost += rec.cost;
            *block_earliest = Some(match *block_earliest {
                Some(prev) => prev.min(rec.ms),
                None => rec.ms,
            });
        }
    }
}

fn scan_jsonl_dir(dir: &Path, st: &mut LocalStats, block_earliest: &mut Option<i64>) -> bool {
    let mut found = false;
    let Ok(entries) = std::fs::read_dir(dir) else { return false };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            if scan_jsonl_dir(&p, st, block_earliest) {
                found = true;
            }
        } else if p.extension().and_then(|x| x.to_str()) == Some("jsonl") {
            scan_jsonl_file(&p, st, block_earliest);
            found = true;
        }
    }
    found
}

/// 解析 `base/<dir>/**/*.jsonl` 的 usage；dirs 为候选子目录（projects / sessions 等）。
pub fn jsonl_stats(base: &Path, dirs: &[&str]) -> Option<LocalStats> {
    let mut st = LocalStats::default();
    let mut found = false;
    let mut block_earliest: Option<i64> = None;
    for d in dirs {
        let dir = if Path::new(d).is_absolute() {
            PathBuf::from(d)
        } else {
            base.join(d)
        };
        if dir.is_dir() && scan_jsonl_dir(&dir, &mut st, &mut block_earliest) {
            found = true;
        }
    }
    if st.block_tokens > 0 {
        if let Some(first_ms) = block_earliest {
            let elapsed_mins = ((now_ms() - first_ms).max(60_000) as f64) / 60_000.0;
            st.burn_rate_tpm = (st.block_tokens as f64 / elapsed_mins).round() as u64;
        }
    }
    found.then_some(st)
}
