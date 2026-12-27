//! 微软在线神经语音（Microsoft Edge Read Aloud Neural TTS）
//!
//! 直接通过 TLS + RFC 6455 WebSocket 连接 `speech.platform.bing.com` 合成自然人声 MP3，
//! 返回 `data:audio/mpeg;base64,...` 给前端 `<audio>` 播放；内置 48 条内存 LRU 缓存，
//! 相同播报词二次命中 0ms。离线或网络异常时向上返回 Err，由前端自动回退本地语音或柔和提示音。

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use rand_core::{OsRng, RngCore};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};

const EDGE_HOST: &str = "speech.platform.bing.com";
const EDGE_PORT: u16 = 443;
const TRUSTED_CLIENT_TOKEN: &str = "6A5AA1D4EAFF4E9FB37E23D68491D6F4";
const SEC_MS_GEC_VERSION: &str = "2-155.0.4283.45";
const CHROMIUM_MAJOR: &str = "155";
const OUTPUT_FORMAT: &str = "audio-24khz-48kbitrate-mono-mp3";
const DEFAULT_VOICE: &str = "zh-CN-XiaoxiaoNeural";
const CACHE_CAP: usize = 48;
const MAX_AUDIO_BYTES: usize = 2 * 1024 * 1024;
const MAX_TEXT_CHARS: usize = 160;

/// 支持的微软在线神经语音音色（设置页下拉与后端白名单保持一致）
pub const KNOWN_VOICES: &[&str] = &[
    "zh-CN-XiaoxiaoNeural",
    "zh-CN-YunxiNeural",
    "zh-CN-XiaoyiNeural",
    "zh-CN-YunjianNeural",
    "zh-CN-YunyangNeural",
    "zh-CN-liaoning-XiaobeiNeural",
    "zh-CN-shaanxi-XiaoniNeural",
    "en-US-JennyNeural",
    "en-US-GuyNeural",
];

pub fn normalize_voice(v: &str) -> String {
    let trimmed = v.trim();
    if KNOWN_VOICES.contains(&trimmed) {
        trimmed.to_string()
    } else {
        DEFAULT_VOICE.to_string()
    }
}

fn cache() -> &'static Mutex<VecDeque<(String, String)>> {
    static CACHE: OnceLock<Mutex<VecDeque<(String, String)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(VecDeque::with_capacity(CACHE_CAP)))
}

fn tls_config() -> Arc<ClientConfig> {
    static CFG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    CFG.get_or_init(|| {
        let mut roots = RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let cfg = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("tls versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
        Arc::new(cfg)
    })
    .clone()
}

// ── Edge Read Aloud Sec-MS-GEC v2（<16 hex CS64>-<64 hex SHA256>）──────────

const SHA256_INITIAL: [u32; 8] = [
    0x6A09E667, 0xBB67AE85, 0x3C6EF372, 0xA54FF53A,
    0x510E527F, 0x9B05688C, 0x1F83D9AB, 0x5BE0CD19,
];
const SHA256_STATE: [u32; 8] = [
    0xFD9FBEA2, 0x91243CE7, 0xBE499094, 0xCD2E1E0A,
    0x6C006F49, 0x04BD35AB, 0xFEB0A7E4, 0x03EFFBD2,
];
const SHA256_SCHEDULE: [u32; 14] = [
    0xEB24BF9E, 0x1558691F, 0xA0C09EE2, 0x0CFA32BA,
    0xA622EE8C, 0xD1DD9491, 0xC0DD25A0, 0xF9E70AB6,
    0xF0C31573, 0x7058CE4E, 0x7188E606, 0x00E5AB33,
    0xD258B060, 0x72766564,
];
const SHA256_K: [u32; 64] = [
    0x428A2F98, 0x71374491, 0xB5C0FBCF, 0xE9B5DBA5, 0x3956C25B, 0x59F111F1, 0x923F82A4, 0xAB1C5ED5,
    0xD807AA98, 0x12835B01, 0x243185BE, 0x550C7DC3, 0x72BE5D74, 0x80DEB1FE, 0x9BDC06A7, 0xC19BF174,
    0xE49B69C1, 0xEFBE4786, 0x0FC19DC6, 0x240CA1CC, 0x2DE92C6F, 0x4A7484AA, 0x5CB0A9DC, 0x76F988DA,
    0x983E5152, 0xA831C66D, 0xB00327C8, 0xBF597FC7, 0xC6E00BF3, 0xD5A79147, 0x06CA6351, 0x14292967,
    0x27B70A85, 0x2E1B2138, 0x4D2C6DFC, 0x53380D13, 0x650A7354, 0x766A0ABB, 0x81C2C92E, 0x92722C85,
    0xA2BFE8A1, 0xA81A664B, 0xC24B8B70, 0xC76C51A3, 0xD192E819, 0xD6990624, 0xF40E3585, 0x106AA070,
    0x19A4C116, 0x1E376C08, 0x2748774C, 0x34B0BCB5, 0x391C0CB3, 0x4ED8AA4A, 0x5B9CCA4F, 0x682E6FF3,
    0x748F82EE, 0x78A5636F, 0x84C87814, 0x8CC70208, 0x90BEFFFA, 0xA4506CEB, 0xBEF9A3F7, 0xC67178F2,
];
const SHA256_ADJ: u32 = 0xC9DC06A7;
const SHA256_SIGMA0_ADJ: u32 = 0x059C0B80;
const SHA256_SIGMA1_ADJ: u32 = 0x000B92C0;

const CS64_COEFFS: [(u32, u32); 14] = [
    (0xE82E91B1, 0xB32700D0), (0x44DE24C6, 0x88DFF51D),
    (0x3BEB65BC, 0x29514038), (0xC89C5933, 0xB328CBDF),
    (0x8D1EC211, 0xD405B4D5), (0x314EF5D5, 0x26E55F3C),
    (0xE92491B1, 0x607801C6), (0xF0A5B9D5, 0x82B2C1FB),
    (0x06064CF3, 0xFA51A3DA), (0xDA79FA60, 0x207CC464),
    (0xBED20560, 0x3C3C74F3), (0x89F9C9F8, 0xD2D14B61),
    (0x35FA38C6, 0xBB04A2C1), (0xCB49E3C6, 0xC5626167),
];
const CS64_FACTOR: u32 = 0x82893933;
const CS64_ADJ0: u32 = 0xF2F90B1A;
const CS64_ADJ1: u32 = 0x0B1A0000;

#[inline]
fn sigma0(v: u32) -> u32 {
    v.rotate_right(7) ^ v.rotate_right(18) ^ (v >> 3)
}

#[inline]
fn sigma1(v: u32) -> u32 {
    v.rotate_right(17) ^ v.rotate_right(19) ^ (v >> 10)
}

fn expand_schedule(w: &mut [u32; 64], first: usize) {
    for i in first..64 {
        w[i] = sigma1(w[i - 2])
            .wrapping_add(w[i - 7])
            .wrapping_add(sigma0(w[i - 15]))
            .wrapping_add(w[i - 16]);
    }
}

fn sha256_rounds(state: [u32; 8], w: &[u32; 64], first_round: usize) -> [u32; 8] {
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
    for i in first_round..64 {
        let k = if first_round == 14 && i == 14 {
            SHA256_ADJ
        } else {
            SHA256_K[i]
        };
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = g ^ (e & (f ^ g));
        let t1 = h
            .wrapping_add(s1)
            .wrapping_add(ch)
            .wrapping_add(k)
            .wrapping_add(w[i]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) | (c & (a | b));
        let t2 = s0.wrapping_add(maj);
        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(t1);
        d = c;
        c = b;
        b = a;
        a = t1.wrapping_add(t2);
    }
    [a, b, c, d, e, f, g, h]
}

fn gec_sha256_init(head7: &[u8]) -> [u32; 8] {
    let mut w = [0u32; 64];
    w[14] = ((head7[0] as u32) << 16) | ((head7[1] as u32) << 8) | (head7[2] as u32);
    w[15] = u32::from_be_bytes([head7[3], head7[4], head7[5], head7[6]]);
    for i in 16..30 {
        let mut val = SHA256_SCHEDULE[i - 16];
        if i - 2 >= 14 {
            let s1 = sigma1(w[i - 2]);
            val = val.wrapping_add(if i == 16 { s1 ^ SHA256_SIGMA1_ADJ } else { s1 });
        }
        if i - 7 >= 14 {
            val = val.wrapping_add(w[i - 7]);
        }
        if i - 15 >= 14 {
            let s0 = sigma0(w[i - 15]);
            val = val.wrapping_add(if i == 29 { s0 ^ SHA256_SIGMA0_ADJ } else { s0 });
        }
        w[i] = val;
    }
    w[30] = sigma1(w[28])
        .wrapping_add(w[23])
        .wrapping_add(sigma0(w[15]))
        .wrapping_add(w[14])
        .wrapping_add(SHA256_ADJ)
        .wrapping_sub(SHA256_K[14]);
    expand_schedule(&mut w, 31);
    let working = sha256_rounds(SHA256_STATE, &w, 14);
    let mut out = [0u32; 8];
    for i in 0..8 {
        out[i] = SHA256_INITIAL[i].wrapping_add(working[i]);
    }
    out
}

fn gec_sha256_digest(data: &[u8]) -> [u8; 32] {
    let length = 57 + data.len();
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(&data[7..]);
    padded.push(0x80);
    let zero_pad = (55usize.wrapping_sub(length)) % 64;
    padded.resize(padded.len() + zero_pad, 0);
    padded.extend_from_slice(&((length as u64) * 8).to_be_bytes());

    let mut state = gec_sha256_init(&data[..7]);
    for chunk in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        expand_schedule(&mut w, 16);
        let working = sha256_rounds(state, &w, 0);
        for i in 0..8 {
            state[i] = state[i].wrapping_add(working[i]);
        }
    }
    let mut out = [0u8; 32];
    for i in 0..8 {
        out[i * 4..i * 4 + 4].copy_from_slice(&state[i].to_be_bytes());
    }
    out
}

fn gec_cs64_digest(data: &[u8], digest: &[u8; 32]) -> (u32, u32) {
    let key_a = u32::from_le_bytes([digest[0], digest[1], digest[2], digest[3]]) | 1;
    let key_b = u32::from_le_bytes([digest[4], digest[5], digest[6], digest[7]]) | 1;
    let factors = [
        key_a.wrapping_mul(CS64_FACTOR),
        key_b.wrapping_mul(CS64_FACTOR),
    ];

    let mut terms: Vec<u32> = CS64_COEFFS
        .iter()
        .enumerate()
        .map(|(i, &(c, _))| c.wrapping_mul(factors[i & 1]))
        .collect();
    let mut offsets: Vec<u32> = CS64_COEFFS.iter().map(|&(_, o)| o).collect();

    let mut prefixed = Vec::with_capacity(1 + data.len() + 8);
    prefixed.push(0);
    prefixed.extend_from_slice(data);
    while prefixed.len() % 4 != 0 {
        prefixed.push(0);
    }
    let mut words: Vec<u32> = prefixed
        .chunks_exact(4)
        .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    if words.len() % 2 != 0 {
        words.push(0);
    }

    for (idx, &word) in words.iter().enumerate() {
        let mut term = word.wrapping_mul(if idx & 1 == 0 { key_a } else { key_b });
        let mut offset = word
            .rotate_left(16)
            .wrapping_mul(if idx & 1 == 0 { 0xEF0569FB } else { 0xC31713DB });
        if idx == 0 {
            term = term.wrapping_add(CS64_ADJ0.wrapping_mul(factors[0]));
            offset = offset.wrapping_add(CS64_ADJ1);
        }
        terms.push(term);
        offsets.push(offset);
    }

    let mut swap_acc = 0u32;
    let mut swap_last = 0u32;
    let mut state = 0u32;
    let mut acc = 0u32;
    for i in (0..terms.len()).step_by(2) {
        let (x, y) = (terms[i], terms[i + 1]);
        let t = offsets[i].wrapping_add(x).rotate_left(16);
        let q = t.wrapping_mul(0x76F50F34);
        swap_acc = swap_acc.wrapping_add(q.rotate_left(16).wrapping_mul(0xC3EFEA97).wrapping_add(q));
        let t = offsets[i + 1].wrapping_add(y).rotate_left(16);
        let q = t.wrapping_mul(0x1881CE3C);
        swap_last = q.rotate_left(16).wrapping_mul(0x35BD1EC9).wrapping_add(q);
        swap_acc = swap_acc.wrapping_add(swap_last);

        state = state.wrapping_mul(key_a).wrapping_add(x);
        state = state.rotate_left(16).wrapping_mul(0xCF98B111);
        state = state.rotate_left(16).wrapping_mul(0x87085B9F);
        state = state.rotate_left(16).wrapping_mul(0x12CEB96D);
        state = state.rotate_left(16).wrapping_mul(0x257E1D83);
        acc = acc.wrapping_add(state);

        let t = state.wrapping_mul(key_b).wrapping_add(y);
        let t = t.rotate_left(16).wrapping_mul(0xA27416F5);
        let t = t.rotate_left(16).wrapping_mul(0xD38396FF);
        state = t
            .rotate_left(16)
            .wrapping_mul(0x7C932B89)
            .rotate_left(16)
            .wrapping_mul(0xBFA49F69);
        acc = acc.wrapping_add(state);
    }
    (swap_last ^ state, swap_acc ^ acc)
}

/// 生成 Edge Read Aloud 所需的 `Sec-MS-GEC` v2 校验串（`<16 hex CS64>-<64 hex SHA256>`）。
fn sec_ms_gec(unix_secs: u64) -> String {
    let mut ticks = unix_secs.saturating_add(11_644_473_600);
    ticks -= ticks % 300;
    let ticks_100ns = ticks.saturating_mul(10_000_000);
    let raw = format!("{ticks_100ns}{TRUSTED_CLIENT_TOKEN}");
    let digest = gec_sha256_digest(raw.as_bytes());
    let (c0, c1) = gec_cs64_digest(raw.as_bytes(), &digest);
    let mut cs_bytes = [0u8; 8];
    cs_bytes[0..4].copy_from_slice(&c0.to_le_bytes());
    cs_bytes[4..8].copy_from_slice(&c1.to_le_bytes());
    let mut out = String::with_capacity(81);
    for b in cs_bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02X}");
    }
    out.push('-');
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02X}");
    }
    out
}

fn random_hex_16() -> String {
    let mut b = [0u8; 16];
    OsRng.fill_bytes(&mut b);
    let mut out = String::with_capacity(32);
    for x in b {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{x:02x}");
    }
    out
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() && c != ' ' => {}
            c => out.push(c),
        }
    }
    out
}

fn format_rate(rate: i32) -> String {
    let r = rate.clamp(-50, 50);
    if r >= 0 {
        format!("+{r}%")
    } else {
        format!("{r}%")
    }
}

fn build_ssml(text: &str, voice: &str, rate: i32) -> String {
    let lang = if voice.starts_with("en-US") {
        "en-US"
    } else {
        "zh-CN"
    };
    let rate_str = format_rate(rate);
    let escaped = xml_escape(text);
    format!(
        "<speak version='1.0' xmlns='http://www.w3.org/2001/10/synthesis' xml:lang='{lang}'>\
         <voice name='{voice}'><prosody pitch='+0Hz' rate='{rate_str}' volume='+0%'>{escaped}</prosody></voice>\
         </speak>"
    )
}

/// 合成微软在线神经语音，返回 `data:audio/mpeg;base64,...`。
pub fn synthesize_data_url(
    text: &str,
    voice: Option<&str>,
    rate: Option<i32>,
    proxy_url: Option<&str>,
) -> Result<String, String> {
    let clean: String = text.trim().chars().take(MAX_TEXT_CHARS).collect();
    if clean.is_empty() {
        return Err("播报内容为空".into());
    }
    let voice = normalize_voice(voice.unwrap_or(DEFAULT_VOICE));
    let rate = rate.unwrap_or(0).clamp(-50, 50);
    let cache_key = format!("{voice}|{rate}|{clean}");

    if let Ok(g) = cache().lock() {
        if let Some((_, hit)) = g.iter().find(|(k, _)| k == &cache_key) {
            return Ok(hit.clone());
        }
    }

    let mp3 = fetch_edge_mp3(&clean, &voice, rate, proxy_url)?;
    if mp3.is_empty() {
        return Err("微软语音返回空音频".into());
    }
    let b64 = base64::engine::general_purpose::STANDARD.encode(&mp3);
    let data_url = format!("data:audio/mpeg;base64,{b64}");

    if let Ok(mut g) = cache().lock() {
        if g.len() >= CACHE_CAP {
            g.pop_front();
        }
        g.push_back((cache_key, data_url.clone()));
    }
    Ok(data_url)
}

/// 构造 HTTP 代理 CONNECT 请求报文（若 URL 含 user:pass 则附加 Proxy-Authorization: Basic）。
fn build_proxy_connect_req(u: &tauri::Url, host: &str, port: u16) -> String {
    let mut req = format!(
        "CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n"
    );
    if !u.username().is_empty() || u.password().is_some() {
        let raw = format!("{}:{}", u.username(), u.password().unwrap_or(""));
        let b64 = base64::engine::general_purpose::STANDARD.encode(raw.as_bytes());
        req.push_str(&format!("Proxy-Authorization: Basic {b64}\r\n"));
    }
    req.push_str("\r\n");
    req
}

/// 建立 TCP 连接（显式代理 > 环境变量 / Windows 系统代理；支持 HTTP CONNECT + Basic 鉴权）
fn connect_tcp(proxy_url: Option<&str>) -> Result<TcpStream, String> {
    let timeout = Duration::from_secs(6);
    let resolved = proxy_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| crate::modules::quota::remote::resolve_proxy(true).map(|p| p.url));
    if let Some(proxy) = resolved {
        if let Ok(u) = tauri::Url::parse(&proxy) {
            if matches!(u.scheme(), "http" | "https") {
                if let Some(host) = u.host_str() {
                    let port = u.port().unwrap_or(8080);
                    let addr = format!("{host}:{port}")
                        .to_socket_addrs()
                        .map_err(|e| format!("解析代理地址失败：{e}"))?
                        .next()
                        .ok_or_else(|| "代理地址无解析结果".to_string())?;
                    let mut stream = TcpStream::connect_timeout(&addr, timeout)
                        .map_err(|e| format!("连接代理失败：{e}"))?;
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(8)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                    let connect_req = build_proxy_connect_req(&u, EDGE_HOST, EDGE_PORT);
                    stream
                        .write_all(connect_req.as_bytes())
                        .map_err(|e| format!("代理握手发送失败：{e}"))?;
                    let mut resp = Vec::new();
                    let mut b = [0u8; 1];
                    while resp.len() < 4096 {
                        stream
                            .read_exact(&mut b)
                            .map_err(|e| format!("代理握手读取失败：{e}"))?;
                        resp.push(b[0]);
                        if resp.ends_with(b"\r\n\r\n") {
                            break;
                        }
                    }
                    let head = String::from_utf8_lossy(&resp);
                    if !head.contains(" 200 ") {
                        return Err(format!("代理 CONNECT 拒绝：{}", head.lines().next().unwrap_or("")));
                    }
                    return Ok(stream);
                }
            }
        }
    }

    let addr = (EDGE_HOST, EDGE_PORT)
        .to_socket_addrs()
        .map_err(|e| format!("DNS 解析失败：{e}"))?
        .next()
        .ok_or_else(|| "DNS 无结果".to_string())?;
    let stream = TcpStream::connect_timeout(&addr, timeout)
        .map_err(|e| format!("连接微软语音服务失败：{e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(8)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    Ok(stream)
}

fn fetch_edge_mp3(
    text: &str,
    voice: &str,
    rate: i32,
    proxy_url: Option<&str>,
) -> Result<Vec<u8>, String> {
    let tcp = connect_tcp(proxy_url)?;
    let server_name = ServerName::try_from(EDGE_HOST)
        .map_err(|e| format!("TLS 域名非法：{e}"))?
        .to_owned();
    let conn = ClientConnection::new(tls_config(), server_name)
        .map_err(|e| format!("TLS 初始化失败：{e}"))?;
    let mut tls = StreamOwned::new(conn, tcp);

    let conn_id = random_hex_16();
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let gec = sec_ms_gec(now_secs);
    let mut ws_key_raw = [0u8; 16];
    OsRng.fill_bytes(&mut ws_key_raw);
    let ws_key = base64::engine::general_purpose::STANDARD.encode(ws_key_raw);

    let muid = random_hex_16().to_ascii_uppercase();
    let path = format!(
        "/consumer/speech/synthesize/readaloud/edge/v1?TrustedClientToken={TRUSTED_CLIENT_TOKEN}&Sec-MS-GEC={gec}&Sec-MS-GEC-Version={SEC_MS_GEC_VERSION}&ConnectionId={conn_id}"
    );
    let req = format!(
        "GET {path} HTTP/1.1\r\n\
         Host: {EDGE_HOST}\r\n\
         Pragma: no-cache\r\n\
         Cache-Control: no-cache\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: {ws_key}\r\n\
         Sec-WebSocket-Version: 13\r\n\
         Origin: chrome-extension://jdiccldimpdaibmpdkjnbmckianbfold\r\n\
         Cookie: muid={muid};\r\n\
         User-Agent: Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{CHROMIUM_MAJOR}.0.0.0 Safari/537.36 Edg/{CHROMIUM_MAJOR}.0.0.0\r\n\r\n"
    );
    tls.write_all(req.as_bytes())
        .map_err(|e| format!("WebSocket 握手发送失败：{e}"))?;
    tls.flush().map_err(|e| format!("握手 flush 失败：{e}"))?;

    // 读 HTTP 101 响应头
    let mut head = Vec::with_capacity(512);
    let mut one = [0u8; 1];
    while head.len() < 8192 {
        tls.read_exact(&mut one)
            .map_err(|e| format!("WebSocket 握手响应失败：{e}"))?;
        head.push(one[0]);
        if head.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let head_str = String::from_utf8_lossy(&head);
    if !head_str.starts_with("HTTP/1.1 101") {
        let first = head_str.lines().next().unwrap_or("unknown");
        return Err(format!("微软语音服务拒绝握手：{first}"));
    }

    // 1. 发送 speech.config
    let cfg_msg = format!(
        "Content-Type:application/json; charset=utf-8\r\nPath:speech.config\r\n\r\n\
         {{\"context\":{{\"synthesis\":{{\"audio\":{{\"metadataoptions\":{{\"sentenceBoundaryEnabled\":\"false\",\"wordBoundaryEnabled\":\"false\"}},\"outputFormat\":\"{OUTPUT_FORMAT}\"}}}}}}}}"
    );
    ws_send_text(&mut tls, &cfg_msg)?;

    // 2. 发送 SSML
    let req_id = random_hex_16();
    let ssml = build_ssml(text, voice, rate);
    let ssml_msg = format!(
        "X-RequestId:{req_id}\r\nContent-Type:application/ssml+xml\r\nPath:ssml\r\n\r\n{ssml}"
    );
    ws_send_text(&mut tls, &ssml_msg)?;

    // 3. 收取音频二进制帧直到 Path:turn.end
    let mut audio = Vec::with_capacity(16 * 1024);
    loop {
        let (opcode, payload) = ws_read_frame(&mut tls)?;
        match opcode {
            0x1 => {
                // Text frame
                let s = String::from_utf8_lossy(&payload);
                if s.contains("Path:turn.end") {
                    break;
                }
            }
            0x2 => {
                // Binary frame: 2-byte big-endian header length + header + audio bytes
                if let Some(chunk) = extract_audio_chunk(&payload) {
                    if audio.len() + chunk.len() > MAX_AUDIO_BYTES {
                        return Err("音频体积超限".into());
                    }
                    audio.extend_from_slice(chunk);
                }
            }
            0x8 => break, // Close
            0x9 => {
                // Ping -> Pong
                let _ = ws_send_pong(&mut tls, &payload);
            }
            _ => {}
        }
    }
    Ok(audio)
}

fn extract_audio_chunk(payload: &[u8]) -> Option<&[u8]> {
    if payload.len() < 2 {
        return None;
    }
    let header_len = u16::from_be_bytes([payload[0], payload[1]]) as usize;
    let body_start = 2usize.checked_add(header_len)?;
    if body_start > payload.len() {
        return None;
    }
    let header = &payload[2..body_start];
    if !header.windows(10).any(|w| w == b"Path:audio") {
        return None;
    }
    Some(&payload[body_start..])
}

/// 发送客户端掩码文本帧（RFC 6455）
fn ws_send_text<W: Write>(w: &mut W, text: &str) -> Result<(), String> {
    ws_send_masked(w, 0x81, text.as_bytes())
}

fn ws_send_pong<W: Write>(w: &mut W, data: &[u8]) -> Result<(), String> {
    ws_send_masked(w, 0x8A, data)
}

fn ws_send_masked<W: Write>(w: &mut W, first_byte: u8, data: &[u8]) -> Result<(), String> {
    let mut mask = [0u8; 4];
    OsRng.fill_bytes(&mut mask);
    let len = data.len();
    let mut frame = Vec::with_capacity(len + 14);
    frame.push(first_byte);
    if len < 126 {
        frame.push(0x80 | (len as u8));
    } else if len <= 65535 {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        frame.push(0x80 | 127);
        frame.extend_from_slice(&(len as u64).to_be_bytes());
    }
    frame.extend_from_slice(&mask);
    for (i, &b) in data.iter().enumerate() {
        frame.push(b ^ mask[i & 3]);
    }
    w.write_all(&frame)
        .map_err(|e| format!("WebSocket 写帧失败：{e}"))?;
    w.flush().map_err(|e| format!("WebSocket flush 失败：{e}"))?;
    Ok(())
}

/// 读取一条服务端 WebSocket 帧（支持分片续帧合并）
fn ws_read_frame<R: Read>(r: &mut R) -> Result<(u8, Vec<u8>), String> {
    let mut out = Vec::new();
    let mut first_opcode = 0u8;
    loop {
        let mut h = [0u8; 2];
        r.read_exact(&mut h)
            .map_err(|e| format!("WebSocket 读帧头失败：{e}"))?;
        let fin = (h[0] & 0x80) != 0;
        let opcode = h[0] & 0x0F;
        if first_opcode == 0 && opcode != 0 {
            first_opcode = opcode;
        }
        let masked = (h[1] & 0x80) != 0;
        let mut len = (h[1] & 0x7F) as u64;
        if len == 126 {
            let mut ext = [0u8; 2];
            r.read_exact(&mut ext)
                .map_err(|e| format!("WebSocket 读长度失败：{e}"))?;
            len = u16::from_be_bytes(ext) as u64;
        } else if len == 127 {
            let mut ext = [0u8; 8];
            r.read_exact(&mut ext)
                .map_err(|e| format!("WebSocket 读长长度失败：{e}"))?;
            len = u64::from_be_bytes(ext);
        }
        if len > MAX_AUDIO_BYTES as u64 {
            return Err("WebSocket 帧超长".into());
        }
        let mut mask = [0u8; 4];
        if masked {
            r.read_exact(&mut mask)
                .map_err(|e| format!("WebSocket 读掩码失败：{e}"))?;
        }
        let mut payload = vec![0u8; len as usize];
        r.read_exact(&mut payload)
            .map_err(|e| format!("WebSocket 读载荷失败：{e}"))?;
        if masked {
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= mask[i & 3];
            }
        }
        out.extend_from_slice(&payload);
        if fin {
            return Ok((first_opcode, out));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sec_ms_gec_v2_produces_16_dash_64_upper_hex() {
        let g = sec_ms_gec(1_700_000_000);
        let parts: Vec<&str> = g.split('-').collect();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].len(), 16);
        assert_eq!(parts[1].len(), 64);
        assert!(parts.iter().all(|p| p.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_lowercase())));
        // 同一 5 分钟窗口内结果稳定一致
        assert_eq!(sec_ms_gec(1_700_000_000), sec_ms_gec(1_700_000_099));
    }

    #[test]
    #[ignore]
    fn live_edge_tts_smoke() {
        let url = synthesize_data_url("你好，任务已完成。", Some("zh-CN-XiaoxiaoNeural"), Some(0), None)
            .expect("微软在线神经语音应返回 MP3");
        assert!(url.starts_with("data:audio/mpeg;base64,"));
        assert!(url.len() > 2000, "MP3 数据不应过短: {}", url.len());
    }

    #[test]
    fn ssml_escapes_xml_and_clamps_rate() {
        let s = build_ssml("DeepSeek <完成> & OK", "zh-CN-XiaoxiaoNeural", 99);
        assert!(s.contains("&lt;完成&gt; &amp; OK"));
        assert!(s.contains("rate='+50%'"));
        let s2 = build_ssml("hi", "en-US-JennyNeural", -80);
        assert!(s2.contains("xml:lang='en-US'"));
        assert!(s2.contains("rate='-50%'"));
    }

    #[test]
    fn extract_audio_chunk_parses_binary_header() {
        let hdr = b"X-RequestId:123\r\nContent-Type:audio/mpeg\r\nPath:audio\r\n";
        let mut buf = (hdr.len() as u16).to_be_bytes().to_vec();
        buf.extend_from_slice(hdr);
        buf.extend_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
        assert_eq!(extract_audio_chunk(&buf), Some(&[0xFF, 0xFB, 0x90, 0x00][..]));
    }

    #[test]
    fn normalize_voice_falls_back_to_xiaoxiao() {
        assert_eq!(normalize_voice("zh-CN-YunxiNeural"), "zh-CN-YunxiNeural");
        assert_eq!(normalize_voice("invalid-voice"), DEFAULT_VOICE);
    }

    #[test]
    fn build_proxy_connect_req_includes_basic_auth_when_present() {
        let auth_url = tauri::Url::parse("http://alice:secret@127.0.0.1:7890").unwrap();
        let req = build_proxy_connect_req(&auth_url, EDGE_HOST, EDGE_PORT);
        let expected = base64::engine::general_purpose::STANDARD.encode(b"alice:secret");
        assert!(req.contains(&format!("Proxy-Authorization: Basic {expected}\r\n")));

        let plain_url = tauri::Url::parse("http://127.0.0.1:7890").unwrap();
        let req2 = build_proxy_connect_req(&plain_url, EDGE_HOST, EDGE_PORT);
        assert!(!req2.contains("Proxy-Authorization:"));
    }
}
