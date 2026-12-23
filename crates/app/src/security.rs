//! Security helpers: IPC token, SSRF checks, log redaction and
//! URL encoding. Split out of main.rs.

pub fn make_token(seed: u64) -> String {
    // CSPRNG from the OS; seed only mixes in as extra entropy.
    let mut bytes = [0u8; 16];
    let _ = seed;
    getrandom::fill(&mut bytes).expect("sem aleatoriedade do sistema para o token IPC");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn is_public_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            let o = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || o[0] == 0
                || (o[0] == 100 && (64..128).contains(&o[1]))
                || o[0] >= 240)
        }
        std::net::IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public_ip(std::net::IpAddr::V4(v4));
            }
            let seg = v6.segments();
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (seg[0] & 0xfe00) == 0xfc00
                || (seg[0] & 0xffc0) == 0xfe80
                || (seg[0] == 0x0064 && seg[1] == 0xff9b)
                || seg[0] == 0x2002)
        }
    }
}

pub fn is_public_http_url(url: &str) -> bool {
    use std::net::ToSocketAddrs;
    let lower = url.to_ascii_lowercase();
    let default_port = if lower.starts_with("https://") {
        443
    } else if lower.starts_with("http://") {
        80
    } else {
        return false;
    };
    // Parse the host ourselves: core::host_of strips "www.", which
    // would validate a different host than the one ureq fetches.
    // Also drop userinfo and an explicit port (IPv6 in brackets).
    let rest = &url[url.find("://").map(|i| i + 3).unwrap_or(0)..];
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    // Fallback only ever talks to standard web ports.
    let explicit_port = if let Some(end) = authority.find(']') {
        authority[end + 1..].strip_prefix(':').and_then(|p| p.parse::<u16>().ok())
    } else {
        authority.rsplit_once(':').and_then(|(_, p)| p.parse::<u16>().ok())
    };
    if let Some(port) = explicit_port {
        if port != 80 && port != 443 {
            return false;
        }
    }
    let host = if let Some(end) = authority.find(']') {
        authority[..=end].to_string()
    } else {
        authority.split(':').next().unwrap_or("").to_string()
    }
    .trim_start_matches('[')
    .trim_end_matches(']')
    .trim_end_matches('.')
    .to_ascii_lowercase();
    if host.is_empty() || host == "localhost" || host.ends_with(".local") {
        return false;
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return is_public_ip(ip);
    }
    // Resolve DNS: names like 127.0.0.1.nip.io must not slip through.
    match (host.as_str(), default_port).to_socket_addrs() {
        Ok(addrs) => {
            let mut found = false;
            for addr in addrs {
                found = true;
                if !is_public_ip(addr.ip()) {
                    return false;
                }
            }
            found
        }
        Err(_) => false,
    }
}

pub fn redact_urls(message: &str) -> String {
    // Strip query strings and fragments (tokens, signed links) from
    // any URL before it reaches the log file.
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    loop {
        let lower = rest.to_ascii_lowercase();
        let pos = ["http://", "https://"]
            .iter()
            .filter_map(|scheme| lower.find(scheme))
            .min();
        let Some(pos) = pos else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..pos]);
        let url = &rest[pos..];
        let end = url
            .find(|c: char| c.is_whitespace() || c == '"' || c == '\'')
            .unwrap_or(url.len());
        let (url, tail) = url.split_at(end);
        let cut = url.find(['?', '#']).unwrap_or(url.len());
        let shown = &url[..cut];
        // Strip user:password@ credentials.
        // Only an '@' inside the authority counts, not one in the path.
        let start = shown.find("://").map_or(0, |i| i + 3);
        let authority_end = shown[start..].find('/').map_or(shown.len(), |i| start + i);
        let shown = match shown[start..authority_end].rfind('@') {
            Some(at) => format!("{}{}", &shown[..start], &shown[start + at + 1..]),
            None => shown.to_string(),
        };
        out.push_str(&shown);
        if cut < url.len() {
            out.push_str("?...");
        }
        rest = tail;
    }
    out
}

pub fn percent_encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub fn resolve_redirect(base: &str, location: &str) -> String {
    if location.starts_with("http://") || location.starts_with("https://") {
        return location.to_string();
    }
    let scheme_end = base.find("://").map(|i| i + 3).unwrap_or(0);
    let host_end = base[scheme_end..]
        .find('/')
        .map(|i| scheme_end + i)
        .unwrap_or(base.len());
    if let Some(rest) = location.strip_prefix("//") {
        let scheme = &base[..scheme_end];
        return format!("{scheme}{rest}");
    }
    if location.starts_with('/') {
        return format!("{}{location}", &base[..host_end]);
    }
    if location.starts_with('?') || location.starts_with('#') {
        let cut = base.find(['?', '#']).unwrap_or(base.len());
        return format!("{}{location}", &base[..cut]);
    }
    // Relative to the base's directory. Strip query/fragment first
    // so a "/" inside the query cannot become the cut point, and a
    // base without any path resolves against the root.
    let path_end = base.find(['?', '#']).unwrap_or(base.len());
    let path = &base[..path_end];
    if path_end <= host_end {
        return format!("{}/{location}", &base[..host_end]);
    }
    let dir_end = path.rfind('/').map(|i| i + 1).unwrap_or(host_end + 1);
    format!("{}{location}", &base[..dir_end])
}
