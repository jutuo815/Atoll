use base64::Engine as _;
use ed25519_dalek::pkcs8::DecodePrivateKey;
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{json, Value};
use std::sync::Mutex;
use std::time::Duration;

use crate::engine::config::{QWeatherCfg, WxCfg};
use super::parse::{parse_aqi_v1, parse_aqi_v7};
use super::{epoch_secs, reserve_qweather_call, AqiMem, AQI_MEM_TTL};
pub(crate) fn b64url(data: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(data)
}

/// 用一把已解析的 Ed25519 私钥签和风天气要求的 JWT（EdDSA）
/// 官方 payload：iss=开发者 ID（Q 开头）、sub=项目 ID、iat、exp（见身份认证文档）
pub(crate) fn sign_jwt(key: &SigningKey, kid: &str, iss: &str, sub: &str, now: u64) -> String {
    let header = json!({ "alg": "EdDSA", "kid": kid.trim() }).to_string();
    let payload = json!({
        "iss": iss.trim(),
        "sub": sub.trim(),
        "iat": now.saturating_sub(30),
        "exp": now + 900,
    })
    .to_string();
    let signing_input = format!("{}.{}", b64url(header.as_bytes()), b64url(payload.as_bytes()));
    let sig = key.sign(signing_input.as_bytes());
    format!("{signing_input}.{}", b64url(&sig.to_bytes()))
}

/// 解 PKCS#8 PEM（`-----BEGIN PRIVATE KEY-----` 的 Ed25519 私钥）→ DER → SigningKey。
/// 自己剥 PEM 头尾再 base64 解码，不依赖 pkcs8 的 pem feature。
pub(crate) fn parse_private_pem(pem: &str) -> Result<SigningKey, String> {
    let body: String = pem
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.starts_with("-----") && !l.is_empty())
        .collect();
    let der = base64::engine::general_purpose::STANDARD
        .decode(body.as_bytes())
        .map_err(|e| format!("私钥不是合法 PEM（base64 解不开）：{e}"))?;
    SigningKey::from_pkcs8_der(&der)
        .map_err(|e| format!("私钥解析失败（需要 Ed25519 PKCS#8 PEM）：{e}"))
}

pub(crate) fn sign_jwt_with_pem(pem: &str, kid: &str, iss: &str, sub: &str, now: u64) -> Result<String, String> {
    let key = parse_private_pem(pem)?;
    Ok(sign_jwt(&key, kid, iss, sub, now))
}

type TokenCache = Option<(String, u64, String, String, String)>; // token, refresh_at, kid, iss, sub

pub(crate) fn token_cache() -> &'static Mutex<TokenCache> {
    static CACHE: std::sync::OnceLock<Mutex<TokenCache>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

pub(crate) fn qweather_token(qw: &QWeatherCfg) -> Result<String, String> {
    let now = epoch_secs();
    {
        let cache = token_cache().lock().map_err(|_| "token 锁坏了".to_string())?;
        if let Some((tok, refresh_at, kid, iss, sub)) = cache.as_ref() {
            if now + 30 < *refresh_at
                && kid == qw.kid.trim()
                && iss == qw.developer_id.trim()
                && sub == qw.sub.trim()
            {
                return Ok(tok.clone());
            }
        }
    }
    let pem_path = crate::engine::paths::qweather_key_file();
    let pem = std::fs::read_to_string(&pem_path).map_err(|e| {
        format!(
            "读不到和风私钥 {}（{e}）：把 Ed25519 私钥放到这个位置，再填好开发者 ID / 凭据 ID / 项目 ID / API Host",
            pem_path.display()
        )
    })?;
    // 私钥文件只允许当前用户读写（收紧 ACL；失败只记日志不阻断）
    crate::engine::secret::lock_down_file(&pem_path);
    let token = sign_jwt_with_pem(&pem, &qw.kid, &qw.developer_id, &qw.sub, now)?;
    let mut cache = token_cache().lock().map_err(|_| "token 锁坏了".to_string())?;
    *cache = Some((
        token.clone(),
        now + 720, // 15 分钟有效，提前 ~3 分钟续签
        qw.kid.trim().to_string(),
        qw.developer_id.trim().to_string(),
        qw.sub.trim().to_string(),
    ));
    Ok(token)
}

pub(crate) fn qweather_base(qw: &QWeatherCfg) -> Result<String, String> {
    let raw = qw.host.trim().trim_end_matches('/');
    if raw.is_empty() {
        return Err("未填 API Host（和风控制台 → 项目管理里的专属 API Host）".into());
    }
    let host = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))
        .unwrap_or(raw);
    let host = host.trim_end_matches('/');
    if host.is_empty() {
        return Err("API Host 格式不对".into());
    }
    Ok(format!("https://{host}"))
}

pub(crate) fn http_get_json(url: &str, token: Option<&str>, timeout_ms: u64) -> Result<Value, String> {
    let agent = crate::modules::quota::remote::build_http_agent_for(url);
    let mut req = agent.get(url).timeout(Duration::from_millis(timeout_ms));
    if let Some(t) = token {
        req = req.set("Authorization", &format!("Bearer {t}"));
    }
    match req.call() {
        Ok(resp) => {
            let body = resp.into_string().map_err(|e| format!("读取响应失败：{e}"))?;
            serde_json::from_str(&body).map_err(|e| format!("响应不是 JSON：{e}"))
        }
        Err(ureq::Error::Status(code, resp)) => {
            let body = resp.into_string().unwrap_or_default();
            let detail = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| {
                    v.pointer("/error/detail")
                        .or_else(|| v.pointer("/error/title"))
                        .and_then(|x| x.as_str().map(|s| s.to_string()))
                })
                .unwrap_or_else(|| body.chars().take(100).collect());
            Err(qw_auth_hint(code, &detail))
        }
        Err(e) => Err(format!("请求失败：{e}")),
    }
}

pub(crate) fn qw_auth_hint(code: u16, detail: &str) -> String {
    if code == 401 {
        return format!(
            "HTTP 401 认证失败：请核对「开发者 ID（iss）/ 凭据 ID（kid）/ 项目 ID（sub）/ API Host」是否与这把 Ed25519 私钥（即已上传到和风控制台的公钥）属于同一套，且凭据已启用（服务端原文：{detail}）"
        );
    }
    format!("HTTP {code}：{detail}")
}

/// 和风请求统一出口：先占用一次当日配额（实际发出即计数），达到 980 后直接拒绝
pub(crate) fn qw_get(url: &str, token: &str, timeout_ms: u64) -> Result<Value, String> {
    reserve_qweather_call()?;
    http_get_json(url, Some(token), timeout_ms)
}

pub(crate) fn qw_check_code(what: &str, v: &Value) -> Result<(), String> {
    if let Some(code) = v.get("code").and_then(|x| x.as_str()) {
        if code != "200" {
            return Err(format!("和风{what}返回 code={code}"));
        }
    }
    Ok(())
}
pub(crate) fn fetch_aqi_with<F>(
    mem: &mut Option<AqiMem>,
    now: u64,
    mut request: F,
) -> Option<Value>
where
    F: FnMut(&'static str) -> Result<Value, String>,
{
    let valid_kind = mem.as_ref().and_then(|m| {
        if now.saturating_sub(m.at) < AQI_MEM_TTL {
            Some(m.kind.as_str())
        } else {
            None
        }
    });
    let order: Vec<&'static str> = if valid_kind == Some("v1") {
        vec!["v1", "v7"]
    } else {
        vec!["v7", "v1"]
    };
    for kind in order {
        let Ok(v) = request(kind) else { continue };
        let parsed = if kind == "v7" {
            parse_aqi_v7(&v)
        } else {
            parse_aqi_v1(&v)
        };
        if let Some(out) = parsed {
            *mem = Some(AqiMem {
                kind: kind.to_string(),
                at: now,
            });
            return Some(out);
        }
    }
    None
}

pub(crate) fn qweather_aqi(
    base: &str,
    token: &str,
    wx: &WxCfg,
    now: u64,
    mem: &mut Option<AqiMem>,
) -> Option<Value> {
    let loc = format!("{:.2},{:.2}", wx.lon, wx.lat);
    fetch_aqi_with(mem, now, |kind| {
        if kind == "v7" {
            qw_get(
                &format!("{base}/v7/air/now?location={loc}&lang=zh"),
                token,
                5000,
            )
        } else {
            qw_get(
                &format!("{base}/airquality/v1/current/{:.4}/{:.4}", wx.lat, wx.lon),
                token,
                5000,
            )
        }
    })
}
pub(crate) fn require_qweather(wx: &WxCfg) -> Result<(), String> {
    let qw = &wx.qweather;
    if !qw.enabled {
        return Err("和风天气未启用".into());
    }
    if qw.developer_id.trim().is_empty()
        || qw.kid.trim().is_empty()
        || qw.sub.trim().is_empty()
        || qw.host.trim().is_empty()
    {
        return Err("和风凭据未填完整（开发者 ID / 凭据 ID / 项目 ID / API Host）".into());
    }
    Ok(())
}
