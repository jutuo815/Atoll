// 网络地址安全校验：统一判断一个 URL 是否是「安全的远程地址」或「明文回环地址」。
//
// 用于所有会把 API Key / 凭据带出去的出口（翻译通道、额度中转站等）：
//   · https:// 且带主机名 → 放行
//   · http:// 仅允许本机回环（localhost / 127.0.0.0/8 / ::1），且禁止携带 userinfo
// 其余一律拒绝，防止 `http://localhost.evil.com`、`http://localhost:80@evil.com` 这类
// 前缀匹配绕过导致 API Key 明文外泄。

/// 是否为本机回环 HTTP 地址（严格解析 URL 主机名，拒绝 `localhost.evil.com` 与 userinfo 绕过）。
pub fn is_loopback_http(raw: &str) -> bool {
    let Ok(u) = tauri::Url::parse(raw.trim()) else {
        return false;
    };
    if u.scheme() != "http" {
        return false;
    }
    if !u.username().is_empty() || u.password().is_some() {
        return false;
    }
    let Some(host) = u.host_str() else {
        return false;
    };
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    if let Ok(ip) = host.parse::<std::net::Ipv4Addr>() {
        return ip.is_loopback();
    }
    let v6 = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    if let Ok(ip) = v6.parse::<std::net::Ipv6Addr>() {
        return ip.is_loopback();
    }
    false
}

/// 是否允许作为携带凭据的请求地址：https（有主机）或 http 回环（无 userinfo）。
pub fn is_https_or_loopback(raw: &str) -> bool {
    let Ok(u) = tauri::Url::parse(raw.trim()) else {
        return false;
    };
    match u.scheme() {
        "https" => u.host().is_some(),
        "http" => is_loopback_http(raw),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_loopback_http_and_bypass_attempts() {
        let bad = [
            // 方案要求的绕过用例
            "http://localhost.evil.com",
            "http://127.evil.com",
            "http://[::1].evil.com",
            "http://localhost:80@evil.com",
            // 额外边界
            "http://192.168.1.10:8080",
            "http://8.8.8.8",
            "http://user:pass@localhost:8080",
            "http://127.0.0.1.evil.com",
            "http://localhost.",
            "ftp://localhost/file",
            "file:///etc/passwd",
            "",
            "not a url",
            "https://",
        ];
        for u in bad {
            assert!(
                !is_https_or_loopback(u),
                "应拒绝：{u}"
            );
        }
    }

    #[test]
    fn accepts_https_and_loopback_http() {
        let good = [
            // 方案要求的放行用例
            "https://api.example.com",
            "http://localhost:11434",
            "http://127.0.0.1:8080",
            "http://[::1]:8080",
            // 额外边界
            "https://api.example.com/v1",
            "  https://api.example.com  ",
            "http://localhost",
            "http://LOCALHOST:3000",
            "http://127.0.0.2",
            "http://[0:0:0:0:0:0:0:1]:9000",
        ];
        for u in good {
            assert!(
                is_https_or_loopback(u),
                "应放行：{u}"
            );
        }
    }

    #[test]
    fn is_loopback_http_rejects_prefix_spoofing() {
        assert!(is_loopback_http("http://127.0.0.1:3425/v1"));
        assert!(is_loopback_http("http://localhost:11434/v1"));
        assert!(is_loopback_http("http://[::1]:8080/v1"));
        assert!(!is_loopback_http("http://localhost.evil.com/v1"));
        assert!(!is_loopback_http("http://127.evil.com/v1"));
        assert!(!is_loopback_http("http://alice:pw@127.0.0.1:7890"));
        assert!(!is_loopback_http("https://127.0.0.1:8080"));
    }
}