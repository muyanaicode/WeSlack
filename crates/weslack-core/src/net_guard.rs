//! 零依赖出站 HTTP 安全守卫（SSRF / DNS 重绑定 / 重定向校验 / 跨源凭证剥离 / 响应体上限）。
//!
//! 设计要点（纯 std + 既有 ureq 2.12.1，零新增 Cargo 依赖）：
//! - `is_blocked_ip`: 解包 IPv4-mapped IPv6 `::ffff:0:0/96`，拦截 RFC1918、回环（除非 `allow_loopback`）、
//!   link-local `169.254/16` 与 `fe80::/10`、CGNAT `100.64/10`、NAT64 `64:ff9b::/96`、6to4 `2002::/16`、
//!   Teredo `2001::/32`、未指定、组播、文档与保留地址；
//! - `parse_and_validate_url`: 拒绝混淆 IPv4 字面量（`0x7f.1`、`2130706433`、`0177.0.0.1` 等），
//!   单次 DNS 解析并锁定校验通过的 `SocketAddr` 列表（`ureq::AgentBuilder::resolver`）彻底封死 DNS 重绑定；
//! - `safe_post_json` / `safe_get_text`: 关闭自动重定向，手动跟随最多 5 跳，逐跳重校验 URL/IP，
//!   跨源时剥离 `Authorization`/`Cookie`/`Proxy-Authorization`/`x-api-key`/`apikey`，
//!   301/302/303 将 POST 降级为 GET，并用 `.into_reader().take(max_bytes + 1)` 严格限制响应体大小。

use crate::error::{Result, WeSlackError};
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::time::Duration;

const MAX_REDIRECTS: usize = 5;
const SENSITIVE_HEADERS: &[&str] = &[
    "authorization",
    "cookie",
    "proxy-authorization",
    "x-api-key",
    "apikey",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardedHttpResponse {
    pub status: u16,
    pub body: String,
}

fn unwrap_ipv4_mapped(v6: Ipv6Addr) -> Option<Ipv4Addr> {
    let s = v6.segments();
    if s[0] == 0 && s[1] == 0 && s[2] == 0 && s[3] == 0 && s[4] == 0 && s[5] == 0xffff {
        let [_, _, _, _, _, _, hi, lo] = s;
        Some(Ipv4Addr::new(
            (hi >> 8) as u8,
            (hi & 0xff) as u8,
            (lo >> 8) as u8,
            (lo & 0xff) as u8,
        ))
    } else {
        None
    }
}

fn is_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            if let Some(v4) = unwrap_ipv4_mapped(v6) {
                v4.is_loopback()
            } else {
                v6.is_loopback()
            }
        }
    }
}

/// 判断目标 IP 是否应被 SSRF 策略拦截（自动解包 IPv4-mapped IPv6）。
pub fn is_blocked_ip(ip: IpAddr, allow_loopback: bool) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, c, _d] = v4.octets();
            if a == 127 {
                return !allow_loopback;
            }
            if a == 0 {
                return true; // 未指定 / "this network" 0.0.0.0/8
            }
            if a == 10 {
                return true; // RFC1918
            }
            if a == 172 && (16..=31).contains(&b) {
                return true; // RFC1918
            }
            if a == 192 && b == 168 {
                return true; // RFC1918
            }
            if a == 169 && b == 254 {
                return true; // link-local / cloud metadata
            }
            if a == 100 && (64..=127).contains(&b) {
                return true; // CGNAT RFC6598
            }
            if a == 192 && b == 0 && c == 0 {
                return true; // IETF protocol assignments
            }
            if a == 192 && b == 0 && c == 2 {
                return true; // TEST-NET-1
            }
            if a == 192 && b == 88 && c == 99 {
                return true; // 6to4 relay anycast (deprecated)
            }
            if a == 198 && (b == 18 || b == 19) {
                return true; // benchmarking
            }
            if a == 198 && b == 51 && c == 100 {
                return true; // TEST-NET-2
            }
            if a == 203 && b == 0 && c == 113 {
                return true; // TEST-NET-3
            }
            if a >= 224 {
                return true; // multicast (224/4) + reserved/broadcast (240/4)
            }
            false
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = unwrap_ipv4_mapped(v6) {
                return is_blocked_ip(IpAddr::V4(v4), allow_loopback);
            }
            if v6.is_loopback() {
                return !allow_loopback;
            }
            if v6.is_unspecified() {
                return true;
            }
            let s = v6.segments();
            // multicast ff00::/8
            if (s[0] & 0xff00) == 0xff00 {
                return true;
            }
            // link-local fe80::/10
            if (s[0] & 0xffc0) == 0xfe80 {
                return true;
            }
            // site-local fec0::/10 (deprecated)
            if (s[0] & 0xffc0) == 0xfec0 {
                return true;
            }
            // unique local fc00::/7
            if (s[0] & 0xfe00) == 0xfc00 {
                return true;
            }
            // NAT64 well-known 64:ff9b::/96 & local-use 64:ff9b:1::/48
            if s[0] == 0x0064
                && s[1] == 0xff9b
                && ((s[2] == 0 && s[3] == 0 && s[4] == 0 && s[5] == 0) || s[2] == 1)
            {
                return true;
            }
            // 6to4 2002::/16
            if s[0] == 0x2002 {
                return true;
            }
            // Teredo 2001::/32
            if s[0] == 0x2001 && s[1] == 0x0000 {
                return true;
            }
            // Documentation 2001:db8::/32
            if s[0] == 0x2001 && s[1] == 0x0db8 {
                return true;
            }
            // Benchmarking 2001:2::/48
            if s[0] == 0x2001 && s[1] == 0x0002 && s[2] == 0 {
                return true;
            }
            // ORCHID / ORCHIDv2 2001:10::/28 & 2001:20::/28
            if s[0] == 0x2001 && ((s[1] & 0xfff0) == 0x0010 || (s[1] & 0xfff0) == 0x0020) {
                return true;
            }
            // Discard 100::/64
            if s[0] == 0x0100 && s[1] == 0 && s[2] == 0 && s[3] == 0 {
                return true;
            }
            // IPv4-translated ::ffff:0:0:0/96
            if s[0] == 0 && s[1] == 0 && s[2] == 0 && s[3] == 0 && s[4] == 0xffff && s[5] == 0 {
                return true;
            }
            // Deprecated IPv4-compatible ::/96 (:: 与 ::1 已在前置分支处理)
            if s[0] == 0 && s[1] == 0 && s[2] == 0 && s[3] == 0 && s[4] == 0 && s[5] == 0 {
                return true;
            }
            false
        }
    }
}

fn is_numeric_ipv4_label(label: &str) -> bool {
    if label.is_empty() {
        return false;
    }
    if let Some(hex) = label.strip_prefix("0x").or_else(|| label.strip_prefix("0X")) {
        return !hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit());
    }
    label.chars().all(|c| c.is_ascii_digit())
}

fn is_obfuscated_ipv4_host(host: &str) -> bool {
    if host.starts_with('[') && host.ends_with(']') {
        return false;
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels.is_empty() {
        return true;
    }
    if labels.iter().all(|l| is_numeric_ipv4_label(l)) {
        return host.parse::<Ipv4Addr>().is_err();
    }
    false
}

/// 内部解析 URL 拆分结果：`(scheme, canonical_host, port, path_and_query)`。
/// `canonical_host` 对 IPv6 含方括号且全部小写，如 `"[::1]"`。
fn parse_url_parts(url: &str) -> Option<(String, String, u16, String)> {
    if url.is_empty()
        || url
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return None;
    }
    let scheme_end = url.find("://")?;
    let scheme = url[..scheme_end].to_ascii_lowercase();
    let default_port = match scheme.as_str() {
        "http" => 80u16,
        "https" => 443u16,
        _ => return None,
    };
    let after_scheme = &url[scheme_end + 3..];
    let split_idx = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..split_idx];
    let rest_raw = &after_scheme[split_idx..];
    let rest_no_frag = rest_raw.split('#').next().unwrap_or("");

    if authority.is_empty() || authority.contains('@') || authority.contains('%') {
        return None;
    }

    let (canonical_host, port) = if let Some(inner) = authority.strip_prefix('[') {
        let (raw_v6, suffix) = inner.split_once(']')?;
        if raw_v6.is_empty() || raw_v6.contains('%') {
            return None;
        }
        let v6 = raw_v6.parse::<Ipv6Addr>().ok()?;
        let port = if suffix.is_empty() {
            default_port
        } else {
            let p_str = suffix.strip_prefix(':')?;
            if p_str.is_empty() || !p_str.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let pn = p_str.parse::<u16>().ok()?;
            if pn == 0 {
                return None;
            }
            pn
        };
        (format!("[{}]", v6), port)
    } else {
        let (raw_host, port) = match authority.split_once(':') {
            Some((h, p_str)) => {
                if p_str.is_empty() || !p_str.chars().all(|c| c.is_ascii_digit()) {
                    return None;
                }
                let pn = p_str.parse::<u16>().ok()?;
                if pn == 0 {
                    return None;
                }
                (h, pn)
            }
            None => (authority, default_port),
        };
        if raw_host.is_empty()
            || raw_host.starts_with('.')
            || raw_host.contains("..")
            || !raw_host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        {
            return None;
        }
        let trimmed_host = raw_host
            .strip_suffix('.')
            .unwrap_or(raw_host)
            .to_ascii_lowercase();
        if trimmed_host.is_empty() {
            return None;
        }
        (trimmed_host, port)
    };

    let path_and_query = if rest_no_frag.is_empty() {
        "/".to_string()
    } else if rest_no_frag.starts_with('?') {
        format!("/{}", rest_no_frag)
    } else {
        rest_no_frag.to_string()
    };

    Some((scheme, canonical_host, port, path_and_query))
}

/// 规范化提取 http(s) URL 的 `(scheme, host, port)`，拒绝 userinfo、反斜杠、空白、控制字符、非 http(s) 与 `%zone`。
pub fn normalized_url_origin(url: &str) -> Option<(String, String, u16)> {
    let (scheme, host, port, _) = parse_url_parts(url)?;
    Some((scheme, host, port))
}

fn format_origin_authority(scheme: &str, host: &str, port: u16) -> String {
    let is_default = (scheme == "http" && port == 80) || (scheme == "https" && port == 443);
    if is_default {
        host.to_string()
    } else {
        format!("{}:{}", host, port)
    }
}

/// 校验解析出的 SocketAddr 集合：非空，且不得包含受阻断 IP；
/// 仅当 `allow_loopback` 为 true 且**所有**解析地址均为回环地址时才放行回环。
pub fn validate_resolved_addrs(addrs: &[SocketAddr], allow_loopback: bool) -> Result<()> {
    if addrs.is_empty() {
        return Err(WeSlackError::InvalidInput("无法解析目标主机 IP 地址".into()));
    }
    let all_loopback = addrs.iter().all(|a| is_loopback_ip(a.ip()));
    let effective_allow_loopback = allow_loopback && all_loopback;
    for addr in addrs {
        if is_blocked_ip(addr.ip(), effective_allow_loopback) {
            return Err(WeSlackError::InvalidInput(format!(
                "目标地址解析到受阻断的内网、回环或保留 IP：{}",
                addr.ip()
            )));
        }
    }
    Ok(())
}

/// 校验 URL 合法性、拒绝混淆 IP、执行单次 DNS 解析并验证全部 IP，返回 `(规范化 URL, 已锁定 SocketAddr 列表)`。
pub fn parse_and_validate_url(
    url: &str,
    allow_loopback: bool,
) -> Result<(String, Vec<SocketAddr>)> {
    let (scheme, host, port, path_and_query) = parse_url_parts(url).ok_or_else(|| {
        WeSlackError::InvalidInput(
            "URL 非法（仅允许无 userinfo、无反斜杠、无空白控制字符与 %zone 的 http/https 地址）"
                .into(),
        )
    })?;

    if is_obfuscated_ipv4_host(&host) {
        return Err(WeSlackError::InvalidInput(format!(
            "拒绝混淆或非规范 IP 地址：{}",
            host
        )));
    }

    let addrs: Vec<SocketAddr> = if let Some(inner_v6) = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
    {
        let ip = inner_v6
            .parse::<Ipv6Addr>()
            .map_err(|_| WeSlackError::InvalidInput("IPv6 主机地址非法".into()))?;
        vec![SocketAddr::new(IpAddr::V6(ip), port)]
    } else if let Ok(v4) = host.parse::<Ipv4Addr>() {
        vec![SocketAddr::new(IpAddr::V4(v4), port)]
    } else {
        let iter = (host.as_str(), port)
            .to_socket_addrs()
            .map_err(|e| WeSlackError::InvalidInput(format!("DNS 解析失败（{}）：{}", host, e)))?;
        iter.collect()
    };

    validate_resolved_addrs(&addrs, allow_loopback)?;
    let authority = format_origin_authority(&scheme, &host, port);
    let canonical_url = format!("{}://{}{}", scheme, authority, path_and_query);
    Ok((canonical_url, addrs))
}

/// 构造禁用自动重定向并将 DNS 锁定至已校验 `SocketAddr` 集合的 `ureq::Agent`。
pub fn build_pinned_agent(addrs: &[SocketAddr], timeout_secs: u64) -> ureq::Agent {
    let pinned = addrs.to_vec();
    let clamped_connect = timeout_secs.clamp(1, 30);
    let clamped_rw = timeout_secs.max(1);
    ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(clamped_connect))
        .timeout_read(Duration::from_secs(clamped_rw))
        .timeout_write(Duration::from_secs(clamped_rw))
        .resolver(move |_netloc: &str| Ok(pinned.clone()))
        .build()
}

fn is_sensitive_header(name: &str) -> bool {
    SENSITIVE_HEADERS
        .iter()
        .any(|h| name.eq_ignore_ascii_case(h))
}

fn validate_headers(headers: &[(&str, &str)]) -> Result<Vec<(String, String)>> {
    let mut out = Vec::with_capacity(headers.len());
    for (k, v) in headers {
        if k.is_empty()
            || k.chars()
                .any(|c| c.is_control() || c.is_whitespace() || c == ':')
        {
            return Err(WeSlackError::InvalidInput("请求头名称包含非法字符".into()));
        }
        if v.chars().any(|c| c == '\r' || c == '\n' || c == '\0') {
            return Err(WeSlackError::InvalidInput("请求头值包含非法控制字符".into()));
        }
        out.push(((*k).to_string(), (*v).to_string()));
    }
    Ok(out)
}

fn normalize_dot_segments(path: &str) -> String {
    let (raw_path, suffix) = if let Some(q_idx) = path.find('?') {
        (&path[..q_idx], &path[q_idx..])
    } else {
        (path, "")
    };
    let trailing_slash = raw_path.ends_with('/') && raw_path.len() > 1;
    let mut stack: Vec<&str> = Vec::new();
    for seg in raw_path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                stack.pop();
            }
            other => stack.push(other),
        }
    }
    let mut out = String::from("/");
    out.push_str(&stack.join("/"));
    if trailing_slash && !out.ends_with('/') {
        out.push('/');
    }
    out.push_str(suffix);
    out
}

fn resolve_redirect_url(base_url: &str, location: &str) -> Option<String> {
    if location.is_empty()
        || location
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return None;
    }
    let loc_no_frag = location.split('#').next().unwrap_or("");
    if loc_no_frag.is_empty() {
        return None;
    }
    if let Some(colon) = loc_no_frag.find(':') {
        let before_delim = loc_no_frag[..colon]
            .find(['/', '?', '#'])
            .is_none();
        if before_delim {
            let scheme = loc_no_frag[..colon].to_ascii_lowercase();
            return if (scheme == "http" || scheme == "https")
                && loc_no_frag[colon..].starts_with("://")
            {
                Some(loc_no_frag.to_string())
            } else {
                None
            };
        }
    }
    let (base_scheme, base_host, base_port, base_path_query) = parse_url_parts(base_url)?;
    let authority = format_origin_authority(&base_scheme, &base_host, base_port);
    if let Some(scheme_rel) = loc_no_frag.strip_prefix("//") {
        return Some(format!("{}://{}", base_scheme, scheme_rel));
    }
    if loc_no_frag.starts_with('/') {
        return Some(format!(
            "{}://{}{}",
            base_scheme,
            authority,
            normalize_dot_segments(loc_no_frag)
        ));
    }
    let base_path = base_path_query.split('?').next().unwrap_or("/");
    if loc_no_frag.starts_with('?') {
        return Some(format!(
            "{}://{}{}{}",
            base_scheme, authority, base_path, loc_no_frag
        ));
    }
    let dir = match base_path.rfind('/') {
        Some(idx) => &base_path[..=idx],
        None => "/",
    };
    let joined = format!("{}{}", dir, loc_no_frag);
    Some(format!(
        "{}://{}{}",
        base_scheme,
        authority,
        normalize_dot_segments(&joined)
    ))
}

fn read_response_capped(resp: ureq::Response, max_bytes: usize) -> Result<String> {
    let limit = (max_bytes as u64).saturating_add(1);
    let mut reader = resp.into_reader().take(limit);
    let mut buf = Vec::new();
    reader.read_to_end(&mut buf).map_err(|e| {
        WeSlackError::WebhookDeliveryFailed(format!("读取 HTTP 响应失败：{}", e))
    })?;
    if buf.len() > max_bytes {
        return Err(WeSlackError::WebhookDeliveryFailed(format!(
            "HTTP 响应体超过上限 {} 字节",
            max_bytes
        )));
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn execute_guarded(
    initial_url: &str,
    initial_method: &str,
    headers: &[(&str, &str)],
    initial_body: Option<&str>,
    timeout_secs: u64,
    max_bytes: usize,
    allow_loopback: bool,
) -> Result<GuardedHttpResponse> {
    let mut current_headers = validate_headers(headers)?;
    let (initial_canonical, initial_addrs) = parse_and_validate_url(initial_url, allow_loopback)?;
    let initial_origin = normalized_url_origin(&initial_canonical)
        .ok_or_else(|| WeSlackError::InvalidInput("无法解析初始 URL Origin".into()))?;
    let initial_is_loopback =
        allow_loopback && initial_addrs.iter().all(|a| is_loopback_ip(a.ip()));

    let mut current_url = initial_canonical;
    let mut current_addrs = initial_addrs;
    let mut current_method = initial_method.to_string();
    let mut current_body = initial_body.map(str::to_string);
    let mut stripped_cross_origin = false;

    for hop in 0..=MAX_REDIRECTS {
        if hop > 0 {
            let (canon, addrs) = parse_and_validate_url(&current_url, initial_is_loopback)?;
            current_url = canon;
            current_addrs = addrs;
            let hop_origin = normalized_url_origin(&current_url)
                .ok_or_else(|| WeSlackError::InvalidInput("重定向 URL Origin 非法".into()))?;
            if hop_origin != initial_origin && !stripped_cross_origin {
                current_headers.retain(|(k, _)| !is_sensitive_header(k));
                stripped_cross_origin = true;
            }
        }

        let agent = build_pinned_agent(&current_addrs, timeout_secs);
        let mut req = if current_method == "POST" {
            agent.post(&current_url)
        } else {
            agent.get(&current_url)
        };
        let mut has_content_type = false;
        for (k, v) in &current_headers {
            if k.eq_ignore_ascii_case("content-type") {
                has_content_type = true;
            }
            req = req.set(k, v);
        }
        if current_method == "POST" && !has_content_type {
            req = req.set("Content-Type", "application/json");
        }

        let call_res = if current_method == "POST" {
            req.send_string(current_body.as_deref().unwrap_or(""))
        } else {
            req.call()
        };

        let resp = match call_res {
            Ok(r) => r,
            Err(ureq::Error::Status(_code, r)) => r,
            Err(ureq::Error::Transport(t)) => {
                return Err(WeSlackError::WebhookDeliveryFailed(format!(
                    "HTTP 请求传输失败：{}",
                    t
                )));
            }
        };

        let status = resp.status();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if hop == MAX_REDIRECTS {
                return Err(WeSlackError::WebhookDeliveryFailed(format!(
                    "HTTP 重定向次数超过上限（{} 次）",
                    MAX_REDIRECTS
                )));
            }
            let location = resp.header("Location").unwrap_or("").trim().to_string();
            let next_url = resolve_redirect_url(&current_url, &location).ok_or_else(|| {
                WeSlackError::InvalidInput(format!("拒绝非法重定向目标：{}", location))
            })?;
            if matches!(status, 301 | 302 | 303) && current_method == "POST" {
                current_method = "GET".to_string();
                current_body = None;
                current_headers.retain(|(k, _)| {
                    !k.eq_ignore_ascii_case("content-type")
                        && !k.eq_ignore_ascii_case("content-length")
                });
            }
            current_url = next_url;
            continue;
        }

        let body = read_response_capped(resp, max_bytes)?;
        return Ok(GuardedHttpResponse { status, body });
    }

    Err(WeSlackError::WebhookDeliveryFailed(
        "HTTP 重定向流程异常终止".into(),
    ))
}

/// 通过 SSRF/DNS-pinning/重定向守卫发送 HTTP POST JSON 请求。
pub fn safe_post_json(
    url: &str,
    headers: &[(&str, &str)],
    body_json: &str,
    timeout_secs: u64,
    max_bytes: usize,
    allow_loopback: bool,
) -> Result<GuardedHttpResponse> {
    execute_guarded(
        url,
        "POST",
        headers,
        Some(body_json),
        timeout_secs,
        max_bytes,
        allow_loopback,
    )
}

/// 通过 SSRF/DNS-pinning/重定向守卫发送 HTTP GET 请求并返回文本响应。
pub fn safe_get_text(
    url: &str,
    headers: &[(&str, &str)],
    timeout_secs: u64,
    max_bytes: usize,
    allow_loopback: bool,
) -> Result<GuardedHttpResponse> {
    execute_guarded(
        url,
        "GET",
        headers,
        None,
        timeout_secs,
        max_bytes,
        allow_loopback,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn blocks_private_obfuscated_and_mapped_ips() {
        let blocked = [
            "0.0.0.0",
            "10.0.0.1",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "100.127.255.254",
            "192.0.2.1",
            "198.18.0.1",
            "198.51.100.1",
            "203.0.113.1",
            "224.0.0.1",
            "240.0.0.1",
            "255.255.255.255",
            "::",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "::ffff:10.0.0.5",
            "fe80::1",
            "fc00::1",
            "fd12:3456::1",
            "64:ff9b::10.0.0.1",
            "64:ff9b::7f00:1",
            "2002:7f00:1::1",
            "2001::1",
            "2001:db8::1",
            "ff02::1",
        ];
        for s in blocked {
            let ip: IpAddr = s.parse().expect("valid ip");
            assert!(is_blocked_ip(ip, false), "expected blocked: {s}");
        }
        assert!(!is_blocked_ip("127.0.0.1".parse().unwrap(), true));
        assert!(is_blocked_ip("127.0.0.1".parse().unwrap(), false));
        assert!(!is_blocked_ip("::ffff:127.0.0.1".parse().unwrap(), true));
        assert!(!is_blocked_ip("::1".parse().unwrap(), true));
        assert!(is_blocked_ip("::1".parse().unwrap(), false));
        assert!(!is_blocked_ip("93.184.216.34".parse().unwrap(), false));
        assert!(!is_blocked_ip("2606:2800:220:1:248:1893:25c8:1946".parse().unwrap(), false));
    }

    #[test]
    fn rejects_obfuscated_urls_and_userinfo_and_zone() {
        for bad in [
            "http://0x7f.1/a",
            "http://2130706433/a",
            "http://0177.0.0.1/a",
            "http://127.1/a",
            "http://user:pass@example.com/a",
            "https://example.com\\@127.0.0.1/a",
            "http://[fe80::1%25eth0]/a",
            "file:///etc/passwd",
            "https://example.com/a\r\nHost: evil",
            " https://example.com/a",
        ] {
            assert!(parse_and_validate_url(bad, true).is_err(), "expected err: {bad}");
        }
        assert_eq!(
            normalized_url_origin("HTTPS://Example.COM/path?q=1"),
            Some(("https".to_string(), "example.com".to_string(), 443))
        );
        assert_eq!(
            normalized_url_origin("http://[::1]:8080/v1"),
            Some(("http".to_string(), "[::1]".to_string(), 8080))
        );
        assert!(validate_resolved_addrs(
            &[
                "93.184.216.34:443".parse().unwrap(),
                "127.0.0.1:443".parse().unwrap()
            ],
            true
        )
        .is_err());
    }

    fn read_http_request(stream: &mut std::net::TcpStream) -> String {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let mut raw = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            match stream.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    raw.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&raw);
                    if let Some(hdr_end) = text.find("\r\n\r\n") {
                        let cl = text[..hdr_end]
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .and_then(|v| v.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if raw.len() >= hdr_end + 4 + cl {
                            break;
                        }
                    }
                }
                Err(_) => break,
            }
        }
        String::from_utf8_lossy(&raw).into_owned()
    }

    #[test]
    fn redirect_strips_secrets_downgrades_post_blocks_ssrf_and_caps_body() {
        // Target listener (second origin)
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        let target_port = target.local_addr().unwrap().port();
        let target_handle = thread::spawn(move || {
            let (mut s, _) = target.accept().unwrap();
            let req = read_http_request(&mut s);
            let body = r#"{"ok":true}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = s.write_all(resp.as_bytes());
            req
        });

        // Source listener redirecting 302 -> target origin
        let src = TcpListener::bind("127.0.0.1:0").unwrap();
        let src_port = src.local_addr().unwrap().port();
        let src_handle = thread::spawn(move || {
            let (mut s, _) = src.accept().unwrap();
            let _ = read_http_request(&mut s);
            let resp = format!(
                "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{}/land\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                target_port
            );
            let _ = s.write_all(resp.as_bytes());
        });

        let res = safe_post_json(
            &format!("http://127.0.0.1:{}/start", src_port),
            &[
                ("Authorization", "Bearer top-secret"),
                ("x-api-key", "k-secret"),
            ],
            r#"{"ping":1}"#,
            5,
            1024,
            true,
        )
        .expect("redirect success");
        assert_eq!(res.status, 200);
        src_handle.join().unwrap();
        let landed_req = target_handle.join().unwrap();
        assert!(landed_req.starts_with("GET /land "));
        let landed_lower = landed_req.to_ascii_lowercase();
        assert!(!landed_lower.contains("top-secret"));
        assert!(!landed_lower.contains("k-secret"));

        // Redirect to metadata IP must abort
        let ssrf_src = TcpListener::bind("127.0.0.1:0").unwrap();
        let ssrf_port = ssrf_src.local_addr().unwrap().port();
        let ssrf_handle = thread::spawn(move || {
            let (mut s, _) = ssrf_src.accept().unwrap();
            let _ = read_http_request(&mut s);
            let resp = "HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest/meta-data\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = s.write_all(resp.as_bytes());
        });
        assert!(safe_get_text(
            &format!("http://127.0.0.1:{}/redir", ssrf_port),
            &[],
            5,
            1024,
            true
        )
        .is_err());
        ssrf_handle.join().unwrap();

        // Oversized body must abort
        let big = TcpListener::bind("127.0.0.1:0").unwrap();
        let big_port = big.local_addr().unwrap().port();
        let big_handle = thread::spawn(move || {
            let (mut s, _) = big.accept().unwrap();
            let _ = read_http_request(&mut s);
            let payload = "A".repeat(2048);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                payload.len(),
                payload
            );
            let _ = s.write_all(resp.as_bytes());
        });
        assert!(safe_get_text(
            &format!("http://127.0.0.1:{}/big", big_port),
            &[],
            5,
            512,
            true
        )
        .is_err());
        big_handle.join().unwrap();
    }
}
