//! Web search and URL helpers for the `!` provider.

/// Percent-encode a query string component (RFC 3986 unreserved characters pass through).
pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// DuckDuckGo search URL for `query`.
pub fn search_url(query: &str) -> String {
    format!("https://duckduckgo.com/?q={}", url_encode(query.trim()))
}

/// Top-level domains common enough that a bare `name.tld` typed into the launcher (without the
/// `!` prefix) is probably meant as a site rather than, say, a file name.
const COMMON_TLDS: [&str; 24] = [
    "com", "org", "net", "io", "dev", "app", "edu", "gov", "info", "me", "co", "ai", "uk", "de",
    "fr", "nl", "eu", "us", "ca", "au", "jp", "ru", "xyz", "sh",
];

/// Like [`as_url`] but bare domains need a common TLD (`notes.txt` is not a site).
pub fn as_url_strict(s: &str) -> Option<String> {
    let url = as_url(s)?;
    let t = s.trim().to_ascii_lowercase();
    if t.contains("://") || url.starts_with("http://") {
        return Some(url);
    }
    let host = t.split(['/', '?', '#', ':']).next().unwrap_or("");
    let tld = host.rsplit('.').next().unwrap_or("");
    COMMON_TLDS.contains(&tld).then_some(url)
}

/// When `s` looks like a URL or a bare domain, the URL to open (`example.com` →
/// `https://example.com`).
pub fn as_url(s: &str) -> Option<String> {
    let s = s.trim();
    if s.is_empty() || s.chars().any(char::is_whitespace) {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    for scheme in ["http://", "https://", "file://"] {
        if lower.starts_with(scheme) {
            return (s.len() > scheme.len()).then(|| s.to_string());
        }
    }
    // host[:port][/path…]
    let (host_port, _rest) = match s.find(['/', '?', '#']) {
        Some(i) => (&s[..i], &s[i..]),
        None => (s, ""),
    };
    let host = match host_port.rsplit_once(':') {
        Some((h, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => h,
        Some(_) => return None,
        None => host_port,
    };
    if host.eq_ignore_ascii_case("localhost") {
        return Some(format!("http://{s}"));
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 {
        return None;
    }
    let label_ok = |l: &&str| {
        !l.is_empty()
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    if !labels.iter().all(label_ok) {
        return None;
    }
    // IPv4 address.
    if labels.len() == 4
        && labels.iter().all(|l| {
            l.len() <= 3 && l.bytes().all(|b| b.is_ascii_digit()) && l.parse::<u8>().is_ok()
        })
    {
        return Some(format!("http://{s}"));
    }
    let tld = labels[labels.len() - 1];
    if !(2..=6).contains(&tld.len()) || !tld.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    Some(format!("https://{s}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_queries() {
        assert_eq!(url_encode("rust wgpu"), "rust%20wgpu");
        assert_eq!(url_encode("a&b=c/d?"), "a%26b%3Dc%2Fd%3F");
        assert_eq!(url_encode("ünï"), "%C3%BCn%C3%AF");
        assert_eq!(
            search_url(" hyprland layer shell "),
            "https://duckduckgo.com/?q=hyprland%20layer%20shell"
        );
    }

    #[test]
    fn detects_urls_and_domains() {
        assert_eq!(
            as_url("example.com").as_deref(),
            Some("https://example.com")
        );
        assert_eq!(
            as_url("github.com/eDEX-OS/eDEX-DE").as_deref(),
            Some("https://github.com/eDEX-OS/eDEX-DE")
        );
        assert_eq!(
            as_url("https://x.org/a?b=c").as_deref(),
            Some("https://x.org/a?b=c")
        );
        assert_eq!(
            as_url("localhost:8080/api").as_deref(),
            Some("http://localhost:8080/api")
        );
        assert_eq!(as_url("192.168.1.1").as_deref(), Some("http://192.168.1.1"));
        assert_eq!(
            as_url("sub.domain.co.uk:443").as_deref(),
            Some("https://sub.domain.co.uk:443")
        );
    }

    #[test]
    fn strict_needs_a_common_tld() {
        assert!(as_url_strict("notes.txt").is_none());
        assert!(as_url("notes.txt").is_some());
        assert!(as_url_strict("kernel.org").is_some());
        assert!(as_url_strict("https://notes.txt").is_some());
        assert!(as_url_strict("localhost:3000").is_some());
    }

    #[test]
    fn rejects_non_urls() {
        for s in [
            "firefox",
            "1.5",
            "2.5*3",
            "hello world.com",
            "org.gnome.Nautilus",
            "a..com",
            "-a.com",
            "foo.c",
            "https://",
            "host:abc",
            "",
            "file.tar.gz2",
        ] {
            assert!(as_url(s).is_none(), "{s:?} is not a URL");
        }
    }
}
