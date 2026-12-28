//! 进程树网络 / I/O 流式脉冲探针（io_stream）—— v3 实现。
//!
//! 设计目标：即使豆包 / Muse 被最小化、UIA 拿不到控件、也不落盘写日志，
//! 只要它正在流式吐字，就能通过「进程树 + 每秒下行字节 / 读操作脉冲」识别为 `run`，
//! 吐完连续 `exit_secs` 秒回落到基线才退出。
//!
//! 为什么独立守护线程 + 内存缓存：`agents::fetch()` 有 2.5s 模块预算，UIA / IO 采样
//! 都不能在请求线程上同步等待。这里每个被观察的 key 由惰性后台线程每 1s 采样一次，
//! `probe()` 只读缓存；线程内任何 Win32 失败都降级为空样本，绝不 panic 主进程。
//!
//! 信号优先级：首选 `GetExtendedTcpTable` + `GetPerTcpConnectionEStats` 统计目标 PID
//! 的 TCP 下行字节；拿不到 e-stats 时兜底用进程树 `GetProcessIoCounters` 的
//! ReadTransferCount / ReadOperationCount / OtherOperationCount 频率特征。
//! 单次采样增量 > 2MB 视为大文件下载 / 更新尖峰，不计入脉冲。

use std::collections::HashMap;
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};

/// 单次 >2MB 的传输视为尖峰（大文件下载 / 模型更新），不算流式生成
const SPIKE_BYTES: u64 = 2 * 1024 * 1024;
/// 缓存采样间隔：后台线程每 1s 刷新一次
const SAMPLE_INTERVAL_MS: i64 = 1_000;

/// 一次采样的双指标结果（纯数据，便于单测构造）
#[derive(Clone, Debug, Default)]
pub struct IoSample {
    /// 下行字节 / 秒（TCP 优先；兜底为进程读字节）
    pub bytes_per_sec: u64,
    /// 操作次数 / 秒（读 + 其他操作）
    pub ops_per_sec: u64,
    /// 主进程是否有可见或最小化的顶层窗口（无窗口的纯后台进程不算 Agent 在干活）
    pub has_window: bool,
    /// 本次采样是否被判定为 >2MB 尖峰
    pub spike: bool,
}

/// 流式状态机输出
#[derive(Clone, Debug)]
pub struct IoOutcome {
    /// "run" | "idle"
    pub state: &'static str,
    pub activity: String,
    pub sample: IoSample,
}

/// 流式状态机内部状态（逐 key 保存，跨采样累计脉冲 / 静默计数）
#[derive(Clone, Debug, Default)]
pub struct IoStreamState {
    /// 连续满足脉冲条件的秒数
    pulse: u32,
    /// 连续静默的秒数
    silent: u32,
    /// 当前是否处于 run
    running: bool,
    /// 上一次采样的累计 TCP 下行字节（用于差分）
    prev_tcp_bytes: u64,
    /// 上一次采样的累计进程读字节（兜底差分）
    prev_io_bytes: u64,
    /// 上一次采样的累计操作次数（差分）
    prev_ops: u64,
    /// 上一次采样时间戳 ms
    prev_ms: i64,
}

/// 纯逻辑判定：给定上一轮状态与本轮样本，推进状态机并输出结论。
/// 与 Win32 解耦，便于单测覆盖 enter / exit / 尖峰等分支。
pub fn evaluate(state: &mut IoStreamState, sample: &IoSample, rule: &super::agent_adapters::IoStreamRule) -> IoOutcome {
    let pulse = sample.has_window
        && !sample.spike
        && sample.bytes_per_sec >= rule.min_bytes_per_sec
        && sample.bytes_per_sec <= rule.max_bytes_per_sec
        && sample.ops_per_sec >= rule.min_ops_per_sec;

    if pulse {
        state.pulse += 1;
        state.silent = 0;
        if !state.running && state.pulse >= rule.enter_secs {
            state.running = true;
        }
    } else {
        state.silent += 1;
        state.pulse = 0;
        if state.running && state.silent >= rule.exit_secs {
            state.running = false;
        }
    }

    let activity = if state.running {
        format!("正在生成（{:.1} KB/s）", sample.bytes_per_sec as f64 / 1024.0)
    } else {
        "待命".to_string()
    };
    IoOutcome {
        state: if state.running { "run" } else { "idle" },
        activity,
        sample: sample.clone(),
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use crate::engine::activate::stem_matches;
    use std::collections::HashSet;
    use windows::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM};
    use windows::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, GetPerTcpConnectionEStats, MIB_TCPROW_LH, MIB_TCPROW_OWNER_PID,
        TCP_ESTATS_DATA_ROD_v0, TCP_TABLE_OWNER_PID_ALL, TcpConnectionEstatsData,
    };
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        GetProcessIoCounters, OpenProcess, IO_COUNTERS, PROCESS_QUERY_INFORMATION,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    };

    /// 进程快照：(pid, ppid, 小写 exe 名，不含 .exe)
    pub fn proc_snapshot() -> Vec<(u32, u32, String)> {
        let mut out = Vec::new();
        let Ok(snap) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
            return out;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = unsafe { Process32FirstW(snap, &mut entry) }.is_ok();
        while more {
            let end = entry
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..end])
                .trim_end_matches(".exe")
                .trim_end_matches(".EXE")
                .to_ascii_lowercase();
            out.push((entry.th32ProcessID, entry.th32ParentProcessID, name));
            more = unsafe { Process32NextW(snap, &mut entry) }.is_ok();
        }
        unsafe {
            let _ = CloseHandle(snap);
        }
        out
    }

    /// 按 key 找主进程 pid，再按 ppid 关系递归展开子进程树
    /// （含 `--type=utility --utility-sub-type=network.mojom.NetworkService` / msedgewebview2 子进程）。
    pub fn tree_pids(keys: &[String], include_children: bool) -> (Vec<u32>, Vec<(u32, u32, String)>) {
        let procs = proc_snapshot();
        let main: Vec<u32> = procs
            .iter()
            .filter(|(_, _, name)| keys.iter().any(|k| stem_matches(name, k)))
            .map(|(pid, _, _)| *pid)
            .collect();
        if !include_children {
            return (main, procs);
        }
        let mut tree: HashSet<u32> = main.iter().copied().collect();
        // BFS 展开：每一轮把 ppid 落在当前树里的子进程并入，直到不再增长
        loop {
            let before = tree.len();
            for (pid, ppid, _) in &procs {
                if tree.contains(ppid) {
                    tree.insert(*pid);
                }
            }
            if tree.len() == before {
                break;
            }
        }
        (tree.into_iter().collect(), procs)
    }

    struct WinList {
        wanted: HashSet<u32>,
        hit: bool,
    }

    unsafe extern "system" fn enum_wins(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let list = &mut *(lparam.0 as *mut WinList);
        if !IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if list.wanted.contains(&pid) {
            list.hit = true;
        }
        BOOL(1)
    }

    /// 主进程集合里是否存在可见或最小化的顶层窗口
    pub fn has_window(pids: &[u32]) -> bool {
        if pids.is_empty() {
            return false;
        }
        let mut list = WinList {
            wanted: pids.iter().copied().collect(),
            hit: false,
        };
        unsafe {
            let _ = EnumWindows(Some(enum_wins), LPARAM(&mut list as *mut _ as isize));
        }
        list.hit
    }

    /// 读取单个进程的 I/O 计数器；打不开（权限 / 已退出）返回 None
    fn io_counters(pid: u32) -> Option<IO_COUNTERS> {
        // 优先 QUERY_INFORMATION（读 IoCounters 的传统权限）；失败再退 LIMITED_INFORMATION
        let handle = unsafe { OpenProcess(PROCESS_QUERY_INFORMATION, false, pid) }
            .or_else(|_| unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
            .ok()?;
        let mut counters = IO_COUNTERS::default();
        let ok = unsafe { GetProcessIoCounters(handle, &mut counters) }.is_ok();
        unsafe {
            let _ = CloseHandle(handle);
        }
        ok.then_some(counters)
    }

    /// 进程树汇总：累计读字节 / 读操作次数（排除 OtherOperationCount，避免 Electron/Chromium 空闲 IPC 噪声）
    fn tree_io(pids: &[u32]) -> (u64, u64) {
        let mut bytes = 0u64;
        let mut ops = 0u64;
        for pid in pids {
            if let Some(c) = io_counters(*pid) {
                bytes = bytes.wrapping_add(c.ReadTransferCount);
                ops = ops.wrapping_add(c.ReadOperationCount);
            }
        }
        (bytes, ops)
    }

    /// TCP 表：统计进程树内已建连连接的 e-stats 累计下行字节（拿不到则返回 0）
    fn tree_tcp_bytes(pids: &[u32]) -> u64 {
        const AF_INET: u32 = 2;
        let pid_set: HashSet<u32> = pids.iter().copied().collect();
        let mut size = 0u32;
        // 第一次调用拿需要的缓冲区大小（地址族 AF_INET）
        let _ = unsafe { GetExtendedTcpTable(None, &mut size, false, AF_INET, TCP_TABLE_OWNER_PID_ALL, 0) };
        if size == 0 {
            return 0;
        }
        let mut buf = vec![0u8; size as usize];
        let res = unsafe {
            GetExtendedTcpTable(
                Some(buf.as_mut_ptr() as *mut _),
                &mut size,
                false,
                AF_INET,
                TCP_TABLE_OWNER_PID_ALL,
                0,
            )
        };
        if res != 0 {
            return 0;
        }
        // 表首是 DWORD 条目数，随后是连续的 MIB_TCPROW_OWNER_PID 数组；缓冲不足 4 字节直接退出。
        if buf.len() < 4 {
            return 0;
        }
        let count = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
        let row_size = std::mem::size_of::<MIB_TCPROW_OWNER_PID>();
        let mut total = 0u64;
        for i in 0..count {
            let off = 4 + i * row_size;
            if off + row_size > buf.len() {
                break;
            }
            // 行结构可能未按字段对齐，用 read_unaligned 读取避免 UB。
            let row = unsafe {
                std::ptr::read_unaligned(buf.as_ptr().add(off) as *const MIB_TCPROW_OWNER_PID)
            };
            if !pid_set.contains(&row.dwOwningPid) {
                continue;
            }
            // ROD（read-only 动态）缓冲里带 DataBytesIn；RW / ROS 不需要就传 None。
            // e-stats 接口要求 MIB_TCPROW_LH 行结构，从 OWNER_PID 行回填地址 / 端口字段。
            let lh = MIB_TCPROW_LH {
                dwLocalAddr: row.dwLocalAddr,
                dwLocalPort: row.dwLocalPort,
                dwRemoteAddr: row.dwRemoteAddr,
                dwRemotePort: row.dwRemotePort,
                ..Default::default()
            };
            let mut rod = TCP_ESTATS_DATA_ROD_v0::default();
            let rod_buf = unsafe {
                std::slice::from_raw_parts_mut(&mut rod as *mut _ as *mut u8, std::mem::size_of::<TCP_ESTATS_DATA_ROD_v0>())
            };
            let ok = unsafe {
                GetPerTcpConnectionEStats(
                    &lh,
                    TcpConnectionEstatsData,
                    None,
                    0,
                    None,
                    0,
                    Some(rod_buf),
                    0,
                )
            };
            if ok == 0 {
                total = total.wrapping_add(rod.DataBytesIn);
            }
        }
        total
    }

    /// 一轮采样：进程树 I/O 差分 + TCP 下行差分，输出本秒双指标
    pub fn sample(keys: &[String], include_children: bool, state: &mut IoStreamState) -> IoSample {
        let (pids, _) = tree_pids(keys, include_children);
        let has_window = has_window(&pids);
        let (io_bytes, ops) = tree_io(&pids);
        let tcp_bytes = tree_tcp_bytes(&pids);

        let now = crate::engine::clock::unix_ms();
        // 首次采样只建立基线，绝不把进程历史累计字节当成首秒脉冲
        if state.prev_ms == 0 {
            state.prev_tcp_bytes = tcp_bytes;
            state.prev_io_bytes = io_bytes;
            state.prev_ops = ops;
            state.prev_ms = now;
            return IoSample {
                bytes_per_sec: 0,
                ops_per_sec: 0,
                has_window,
                spike: false,
            };
        }
        let elapsed = if now > state.prev_ms {
            (now - state.prev_ms) as f64 / 1000.0
        } else {
            1.0
        };
        let elapsed = elapsed.max(0.25); // 防极短间隔把速率放大

        // 首选 TCP 下行字节；e-stats 拿不到（0）时兜底用进程读字节
        let tcp_delta = tcp_bytes.saturating_sub(state.prev_tcp_bytes);
        let io_delta = io_bytes.saturating_sub(state.prev_io_bytes);
        let raw_bytes = if tcp_delta > 0 { tcp_delta } else { io_delta };
        let ops_delta = ops.saturating_sub(state.prev_ops);

        let spike = raw_bytes > SPIKE_BYTES;
        let sample = IoSample {
            bytes_per_sec: (raw_bytes as f64 / elapsed) as u64,
            ops_per_sec: (ops_delta as f64 / elapsed) as u64,
            has_window,
            spike,
        };

        state.prev_tcp_bytes = tcp_bytes;
        state.prev_io_bytes = io_bytes;
        state.prev_ops = ops;
        state.prev_ms = now;
        sample
    }
}

#[cfg(not(windows))]
mod win {
    use super::*;

    pub fn proc_snapshot() -> Vec<(u32, u32, String)> {
        Vec::new()
    }
    pub fn tree_pids(_keys: &[String], _include_children: bool) -> (Vec<u32>, Vec<(u32, u32, String)>) {
        (Vec::new(), Vec::new())
    }
    pub fn sample(_keys: &[String], _include_children: bool, _state: &mut IoStreamState) -> IoSample {
        IoSample::default()
    }
}

struct CacheEntry {
    state: IoStreamState,
    last: Option<IoOutcome>,
    sample_ms: i64,
    scanning: bool,
}

fn cache() -> &'static Mutex<HashMap<String, CacheEntry>> {
    static MAP: OnceLock<Mutex<HashMap<String, CacheEntry>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn now_ms() -> i64 {
    crate::engine::clock::unix_ms()
}

/// 常驻 worker 队列容量：满则丢弃重复刷新请求，下一轮 probe 再补。
const WORKER_QUEUE: usize = 16;

struct ScanReq {
    keys: Vec<String>,
    rule: super::agent_adapters::IoStreamRule,
}

fn worker_sender() -> &'static mpsc::SyncSender<ScanReq> {
    static SENDER: OnceLock<mpsc::SyncSender<ScanReq>> = OnceLock::new();
    SENDER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<ScanReq>(WORKER_QUEUE);
        std::thread::Builder::new()
            .name("agent-io-worker".into())
            .spawn(move || {
                while let Ok(req) = rx.recv() {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        refresh(req.keys, req.rule);
                    }));
                }
            })
            .expect("agent-io 常驻 worker 必须启动成功");
        tx
    })
}

fn dispatch(req: ScanReq) -> bool {
    // 队列满或 worker 退出：返回 false，由调用方复位 scanning，绝不阻塞探测线程。
    worker_sender().try_send(req).is_ok()
}

/// 扫描标记守卫：Drop（含 panic unwind）时在锁内清零 scanning，避免标记永久卡死。
struct ScanningClear {
    cache: &'static Mutex<HashMap<String, CacheEntry>>,
    key: String,
}

impl Drop for ScanningClear {
    fn drop(&mut self) {
        let mut g = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(e) = g.get_mut(&self.key) {
            e.scanning = false;
        }
    }
}

/// 后台一轮采样：短锁取状态 → 无锁执行 win::sample → 短锁写回结果。
/// 任何 Win32 失败都降级为空样本；panic 由 ScanningClear 兜底清零 scanning。
fn refresh(keys: Vec<String>, rule: super::agent_adapters::IoStreamRule) {
    let key = keys.join(",");
    // 短锁：取出状态快照，立即释放锁，采样期间不占缓存锁。
    let mut state: IoStreamState = {
        let mut g = match cache().lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        g.entry(key.clone())
            .or_insert(CacheEntry {
                state: IoStreamState::default(),
                last: None,
                sample_ms: 0,
                scanning: false,
            })
            .state
            .clone()
    };
    // panic 兜底：采样 / 状态推进 panic 时，Drop 守卫清零 scanning。
    let _clear = ScanningClear {
        cache: cache(),
        key: key.clone(),
    };

    let sample = win::sample(&keys, rule.include_child_processes, &mut state);
    let outcome = evaluate(&mut state, &sample, &rule);

    // 完成后短锁写回结果并清零 scanning。
    let mut g = match cache().lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    let entry = g.entry(key).or_insert(CacheEntry {
        state: IoStreamState::default(),
        last: None,
        sample_ms: 0,
        scanning: false,
    });
    entry.state = state;
    entry.last = Some(outcome);
    entry.sample_ms = now_ms();
    entry.scanning = false;
}

/// 供探测层调用：只读缓存；缓存过期则向常驻 worker 投递刷新请求，本轮仍返回上一次结论。
pub fn probe(keys: &[String], rule: &super::agent_adapters::IoStreamRule) -> Option<IoOutcome> {
    if !rule.enabled || keys.is_empty() {
        return None;
    }
    let key = keys.join(",");
    let now = now_ms();
    let need_dispatch = {
        let mut g = match cache().lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        let entry = g.entry(key.clone()).or_insert(CacheEntry {
            state: IoStreamState::default(),
            last: None,
            sample_ms: 0,
            scanning: false,
        });
        let need = now - entry.sample_ms > SAMPLE_INTERVAL_MS && !entry.scanning;
        if need {
            entry.scanning = true;
        }
        need
    };
    if need_dispatch {
        let sent = dispatch(ScanReq {
            keys: keys.to_vec(),
            rule: rule.clone(),
        });
        if !sent {
            let mut g = cache().lock().unwrap_or_else(|e| e.into_inner());
            if let Some(e) = g.get_mut(&key) {
                e.scanning = false;
            }
        }
    }
    let g = match cache().lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    g.get(&key).and_then(|e| e.last.clone())
}

/// 侦察（--inspect）用：返回当前缓存的 (字节/秒, 操作/秒)，无缓存时给 None
pub fn current_sample(keys: &[String], _rule: &super::agent_adapters::IoStreamRule) -> Option<(u64, u64)> {
    let key = keys.join(",");
    let g = cache().lock().ok()?;
    g.get(&key)
        .and_then(|e| e.last.as_ref())
        .map(|o| (o.sample.bytes_per_sec, o.sample.ops_per_sec))
}

/// 侦察用：展开目标主进程的进程树 (pid, ppid, name)
pub fn process_tree(keys: &[String], include_children: bool) -> Vec<(u32, u32, String)> {
    #[cfg(windows)]
    {
        let (pids, procs) = win::tree_pids(keys, include_children);
        let set: std::collections::HashSet<u32> = pids.into_iter().collect();
        procs.into_iter().filter(|(pid, _, _)| set.contains(pid)).collect()
    }
    #[cfg(not(windows))]
    {
        let _ = (keys, include_children);
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::agent_adapters::IoStreamRule;

    fn rule() -> IoStreamRule {
        IoStreamRule {
            enabled: true,
            include_child_processes: true,
            min_bytes_per_sec: 256,
            max_bytes_per_sec: 600_000,
            min_ops_per_sec: 4,
            enter_secs: 2,
            exit_secs: 3,
        }
    }

    fn sample(bytes: u64, ops: u64, has_window: bool) -> IoSample {
        IoSample {
            bytes_per_sec: bytes,
            ops_per_sec: ops,
            has_window,
            spike: false,
        }
    }

    #[test]
    fn enter_needs_two_consecutive_pulses_then_runs() {
        let mut st = IoStreamState::default();
        let r = rule();
        // 第一秒脉冲：未达 enter_secs，仍待命
        let o1 = evaluate(&mut st, &sample(10_000, 10, true), &r);
        assert_eq!(o1.state, "idle");
        // 第二秒脉冲：进入 run
        let o2 = evaluate(&mut st, &sample(10_000, 10, true), &r);
        assert_eq!(o2.state, "run");
    }

    #[test]
    fn exit_needs_three_quiet_seconds() {
        let mut st = IoStreamState::default();
        let r = rule();
        for _ in 0..2 {
            evaluate(&mut st, &sample(10_000, 10, true), &r);
        }
        assert!(st.running);
        // 连续静默但不足 3 秒：仍 run
        for _ in 0..2 {
            evaluate(&mut st, &sample(0, 0, true), &r);
        }
        assert!(st.running);
        // 第三秒静默：退出
        let o = evaluate(&mut st, &sample(0, 0, true), &r);
        assert_eq!(o.state, "idle");
    }

    #[test]
    fn oversize_spike_is_not_a_pulse() {
        let mut st = IoStreamState::default();
        let r = rule();
        let mut big = sample(SPIKE_BYTES + 1, 10, true);
        big.spike = true;
        for _ in 0..5 {
            evaluate(&mut st, &big, &r);
        }
        assert!(!st.running, " >2MB 尖峰不能算流式生成");
    }

    #[test]
    fn background_process_without_window_is_idle() {
        let mut st = IoStreamState::default();
        let r = rule();
        for _ in 0..5 {
            evaluate(&mut st, &sample(10_000, 10, false), &r);
        }
        assert!(!st.running, "无窗口的后台进程脉冲不算 Agent 在干活");
    }

    #[test]
    fn low_ops_below_threshold_is_not_pulse() {
        let mut st = IoStreamState::default();
        let r = rule();
        for _ in 0..5 {
            evaluate(&mut st, &sample(10_000, 1, true), &r);
        }
        assert!(!st.running);
    }
}
