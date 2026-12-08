//! SSRF guard: resolve a URL's host and refuse loopback / private / link-local /
//! CGNAT / cloud-metadata targets before the local server proxies a request to it.
//! Product intent: the media proxy and feed fetcher must only reach public
//! internet hosts the user actually subscribed to.
//!
//! No new dependencies: URL shape parsing is a small std-lib helper, and DNS
//! resolution goes through `tokio::net::lookup_host`.
use anyhow::{anyhow, Result};
use std::net::IpAddr;

/// Extracts scheme and host from an absolute URL string without the `url` crate
/// (which is not a direct dependency of this crate). Handles the shapes that
/// matter here: `http://host[:port]/path?query`, bracketed IPv6 literals, and
/// `userinfo@host` obfuscation.
fn split_url(raw_url: &str) -> Result<(String, String)> {
    let (scheme, rest) = raw_url
        .split_once("://")
        .ok_or_else(|| anyhow!("无效的 URL：{raw_url}"))?;
    if scheme.is_empty() || !scheme.chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.') {
        return Err(anyhow!("无效的 URL 协议：{raw_url}"));
    }
    // Strip path/query/fragment, then any userinfo (user:pass@host would let an
    // attacker smuggle "http://evil@127.0.0.1/" past a naive first-segment split).
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let host_port = authority.rsplit_once('@').map(|(_, h)| h).unwrap_or(authority);
    let host = if let Some(stripped) = host_port.strip_prefix('[') {
        stripped
            .split_once(']')
            .map(|(literal, _)| literal.to_string())
            .ok_or_else(|| anyhow!("无效的 IPv6 字面量：{raw_url}"))?
    } else {
        host_port
            .split_once(':')
            .map(|(h, _)| h.to_string())
            .unwrap_or_else(|| host_port.to_string())
    };
    if host.is_empty() {
        return Err(anyhow!("URL 缺少主机名：{raw_url}"));
    }
    Ok((scheme.to_ascii_lowercase(), host))
}

/// True when `ip` must not be fetched on behalf of a user-supplied URL.
pub fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            o[0] == 127 // loopback
                || o[0] == 0 // "this network" (incl. 0.0.0.0)
                || o[0] == 10 // RFC1918 private
                || (o[0] == 172 && (16..=31).contains(&o[1])) // RFC1918 private
                || (o[0] == 192 && o[1] == 168) // RFC1918 private
                || (o[0] == 169 && o[1] == 254) // link-local incl. cloud metadata 169.254.169.254
                || (o[0] == 100 && (64..=127).contains(&o[1])) // CGNAT 100.64/10
                || (o[0] == 192 && o[1] == 0 && o[2] == 2) // TEST-NET-1
                || (o[0] == 198 && (o[1] == 18 || o[1] == 19)) // benchmarking
                || (o[0] == 198 && o[1] == 51 && o[2] == 100) // TEST-NET-2
                || (o[0] == 203 && o[1] == 0 && o[2] == 113) // TEST-NET-3
                || o[0] >= 224 // multicast + reserved
        }
        IpAddr::V6(v6) => {
            let s = v6.segments();
            if v6.is_loopback() || v6.is_unspecified() {
                return true;
            }
            if (s[0] & 0xfe00) == 0xfc00 || (s[0] & 0xffc0) == 0xfe80 {
                return true; // unique-local fc00::/7, link-local fe80::/10
            }
            if s[0] == 0x0100 && s[1] == 0 && s[2] == 0 && s[3] == 0 {
                return true; // discard-only 100::/64
            }
            if s[5] == 0xffff && s[..5] == [0, 0, 0, 0, 0] {
                return is_forbidden_ip(IpAddr::V4(std::net::Ipv4Addr::new(
                    (s[6] >> 8) as u8,
                    (s[6] & 0xff) as u8,
                    (s[7] >> 8) as u8,
                    (s[7] & 0xff) as u8,
                )));
            }
            false
        }
    }
}

/// True when `raw_url` is an http/https URL whose parsed host matches `root_domain`
/// (exact or subdomain). Prevents substring spoofing like `https://evil.com/?youtube.com`.
pub fn url_has_host(raw_url: &str, root_domain: &str) -> bool {
    let Ok((scheme, host)) = split_url(raw_url) else {
        return false;
    };
    if scheme != "http" && scheme != "https" {
        return false;
    }
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    let target = root_domain.trim_start_matches('.').to_ascii_lowercase();
    h == target || h.ends_with(&format!(".{target}"))
}

#[derive(Debug)]
pub struct SsrfBlocked(pub String);

impl std::fmt::Display for SsrfBlocked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SsrfBlocked {}

pub fn is_blocked_error(err: &anyhow::Error) -> bool {
    err.chain().any(|c| c.is::<SsrfBlocked>())
}

/// Checks that the URL points at a public host. Hostnames are resolved and
/// every resolved address must pass (no "one public + one private" mixed-answer
/// bypass). Callers that follow redirects must re-check every hop before sending.
pub async fn ensure_public_http_url(raw_url: &str) -> Result<()> {
    let (scheme, host) = split_url(raw_url).map_err(|e| anyhow::Error::new(SsrfBlocked(e.to_string())))?;
    if scheme != "http" && scheme != "https" {
        return Err(anyhow::Error::new(SsrfBlocked(format!("仅支持 http/https 地址：{raw_url}"))));
    }
    let addrs: Vec<IpAddr> = match host.parse::<IpAddr>() {
        Ok(ip) => vec![ip],
        Err(_) => tokio::net::lookup_host((host.as_str(), 0))
            .await
            .map_err(|e| anyhow!("无法解析主机 {host}：{e}"))?
            .map(|a| a.ip())
            .collect(),
    };
    if addrs.is_empty() {
        return Err(anyhow!("主机 {host} 没有可用的解析地址"));
    }
    for ip in &addrs {
        if is_forbidden_ip(*ip) {
            return Err(anyhow::Error::new(SsrfBlocked(format!(
                "出于安全考虑，PodDesk 不会代理访问内网或本机地址（{host} → {ip}）。\
                 请确认输入的是公开互联网上的音视频或 RSS 地址。"
            ))));
        }
    }
    Ok(())
}

/// Guard for a `reqwest::Response` whose redirects have already been followed:
/// validates the *final* URL, so a public host 302-ing into an internal
/// address is still caught. Prefer [`safe_send_no_redirect`] for new callers
/// so internal hops are never contacted at all.
#[allow(dead_code)]
pub async fn ensure_public_response_url(res: &reqwest::Response) -> Result<()> {
    ensure_public_http_url(res.url().as_str()).await
}

/// Sends a GET request using a `Policy::none()` client, validating the initial
/// URL and every `3xx` `Location` target via [`ensure_public_http_url`] *before*
/// contacting the next hop.
pub async fn safe_get_with_headers(
    no_redirect_client: &reqwest::Client,
    url: &str,
    extra_headers: Option<&reqwest::header::HeaderMap>,
    timeout: std::time::Duration,
) -> Result<reqwest::Response> {
    const MAX_REDIRECTS: usize = 6;
    let mut current = url.to_string();
    for hop in 0..=MAX_REDIRECTS {
        ensure_public_http_url(&current).await?;
        let mut req = no_redirect_client.get(&current);
        if let Some(h) = extra_headers {
            req = req.headers(h.clone());
        }
        let res = tokio::time::timeout(timeout, req.send())
            .await
            .map_err(|_| anyhow!("请求超时：{current}"))?
            .map_err(crate::net::describe)?;
        if res.status().is_redirection() {
            if hop == MAX_REDIRECTS {
                return Err(anyhow!("重定向次数过多：{url}"));
            }
            let loc = res
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| anyhow!("重定向缺少 Location 头：{current}"))?;
            let next = res.url().join(loc).map_err(|e| anyhow!("无效的重定向地址：{e}"))?;
            current = next.to_string();
            continue;
        }
        return Ok(res);
    }
    Err(anyhow!("重定向次数过多：{url}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn splits_urls_without_the_url_crate() {
        let (scheme, host) = split_url("https://www.youtube.com/watch?v=abc").unwrap();
        assert_eq!((scheme.as_str(), host.as_str()), ("https", "www.youtube.com"));
        let (_, host) = split_url("http://127.0.0.1:14327/api/health").unwrap();
        assert_eq!(host, "127.0.0.1");
        let (_, host) = split_url("http://[::1]:80/x").unwrap();
        assert_eq!(host, "::1");
        // userinfo@ must not smuggle the real host past the parser
        let (_, host) = split_url("http://evil@10.0.0.5/x").unwrap();
        assert_eq!(host, "10.0.0.5");
        assert!(split_url("not-a-url").is_err());
        assert!(split_url("http:///nohost").is_err());
    }

    #[test]
    fn forbids_internal_and_metadata_ranges() {
        let forbid = |s: &str| is_forbidden_ip(s.parse::<IpAddr>().unwrap());
        assert!(forbid("127.0.0.1"));
        assert!(forbid("127.8.8.8"));
        assert!(forbid("0.0.0.0"));
        assert!(forbid("10.1.2.3"));
        assert!(forbid("172.16.0.1"));
        assert!(forbid("172.31.255.255"));
        assert!(forbid("192.168.1.1"));
        assert!(forbid("169.254.169.254")); // cloud metadata
        assert!(forbid("100.64.0.1")); // CGNAT
        assert!(forbid("224.0.0.1")); // multicast
        assert!(forbid("240.0.0.1")); // reserved
        assert!(forbid("198.51.100.7")); // TEST-NET-2
        assert!(forbid("203.0.113.9")); // TEST-NET-3
        // IPv6
        assert!(forbid("::1"));
        assert!(forbid("::"));
        assert!(forbid("fe80::1"));
        assert!(forbid("fc00::1"));
        assert!(forbid("fd12:3456::1"));
        assert!(forbid("100::1")); // RFC 6666 discard-only 100::/64
        assert!(forbid("::ffff:127.0.0.1")); // v4-mapped loopback
        assert!(forbid("::ffff:169.254.169.254")); // v4-mapped metadata
        // Public addresses must pass
        assert!(!forbid("8.8.8.8"));
        assert!(!forbid("1.1.1.1"));
        assert!(!forbid("172.15.0.1")); // just below the private range
        assert!(!forbid("172.32.0.1")); // just above the private range
        assert!(!forbid("100.128.0.1")); // just above CGNAT
        assert!(!forbid("169.255.0.1"));
        assert!(!forbid("2606:4700::1111"));
        assert!(!forbid("::ffff:8.8.8.8")); // v4-mapped public
    }

    #[tokio::test]
    async fn rejects_non_http_schemes_and_private_hosts() {
        assert!(ensure_public_http_url("file:///etc/passwd").await.is_err());
        assert!(ensure_public_http_url("ftp://example.com/a.mp3").await.is_err());
        assert!(ensure_public_http_url("http://127.0.0.1/x.mp3").await.is_err());
        assert!(ensure_public_http_url("http://169.254.169.254/latest/meta-data/").await.is_err());
        assert!(ensure_public_http_url("http://localhost:14327/api/health").await.is_err());
        assert!(ensure_public_http_url("http://192.168.1.10/stream.mp3").await.is_err());
        assert!(ensure_public_http_url("http://evil@10.0.0.5/x.mp3").await.is_err());
        // Public literal IP and public DNS name are allowed.
        assert!(ensure_public_http_url("https://8.8.8.8/").await.is_ok());
        assert!(ensure_public_http_url("https://www.youtube.com/").await.is_ok());
        // A host that fails DNS is an error, not an SSRF pass.
        assert!(ensure_public_http_url("http://this-domain-definitely-does-not-exist-pdesk.invalid/x").await.is_err());
    }

    #[test]
    fn ip_guard_handles_all_ipv4_octet_shapes() {
        let v = |a: u8, b: u8, c: u8, d: u8| IpAddr::V4(Ipv4Addr::new(a, b, c, d));
        assert!(is_forbidden_ip(v(127, 0, 0, 2)));
        assert!(is_forbidden_ip(v(10, 0, 0, 255)));
        assert!(!is_forbidden_ip(v(11, 0, 0, 1)));
    }

    #[test]
    fn matches_parsed_hosts_without_substring_spoofing() {
        assert!(url_has_host("https://www.youtube.com/watch?v=abc", "youtube.com"));
        assert!(url_has_host("https://b23.tv/xyz", "b23.tv"));
        assert!(!url_has_host("https://evil.com/?next=youtube.com", "youtube.com"));
        assert!(!url_has_host("https://evil.com/b23.tv/xyz", "b23.tv"));
        assert!(!url_has_host("https://notyoutube.com/watch", "youtube.com"));
    }
}
