//! Pure logic for Muse Browser: address-bar interpretation and URL helpers.
//! Kept dependency-free so it can be unit-tested on any platform.

/// Marker URL for the internal start page.
pub const HOME_URL: &str = "muse://inicio";

const SEARCH_URL: &str = "https://www.google.com/search?q=";

pub fn search_url_for(engine: &str, query: &str) -> String {
    let base = match engine {
        "bing" => "https://www.bing.com/search?q=",
        "duckduckgo" => "https://duckduckgo.com/?q=",
        "brave" => "https://search.brave.com/search?q=",
        _ => SEARCH_URL,
    };
    format!("{base}{}", percent_encode(query.trim()))
}

pub fn normalize_address_with_engine(input: &str, engine: &str) -> String {
    let text = input.trim();
    let looks_search = !text.is_empty()
        && text != HOME_URL
        && !["https://", "http://", "about:", "data:", "file://", "view-source:", "chrome-extension://", "edge://"]
            .iter()
            .any(|scheme| text.to_ascii_lowercase().starts_with(scheme))
        && (text.contains(char::is_whitespace)
            || (!is_local_host(text.split(['/', '?', '#']).next().unwrap_or(text))
                && !looks_like_domain(text.split(['/', '?', '#']).next().unwrap_or(text))));
    if looks_search {
        search_url_for(engine, text)
    } else {
        normalize_address(text)
    }
}

/// Turn whatever the user typed in the address bar into a URL to load.
///
/// - `youtube.com`            -> `https://youtube.com`
/// - `localhost:3000/app`     -> `http://localhost:3000/app`
/// - `192.168.0.1`            -> `http://192.168.0.1`
/// - `como trocar a senha`    -> Google search
/// - full URLs pass through untouched
pub fn normalize_address(input: &str) -> String {
    let text = input.trim();
    if text.is_empty() || text == HOME_URL {
        return HOME_URL.to_string();
    }
    let lower = text.to_ascii_lowercase();
    for scheme in [
        "https://", "http://", "about:", "data:", "file://", "view-source:",
        "chrome-extension://", "edge://",
    ] {
        if lower.starts_with(scheme) {
            return text.to_string();
        }
    }
    // Anything with spaces is a search, never a host name.
    if text.contains(char::is_whitespace) {
        return search_url(text);
    }
    let host = text.split(['/', '?', '#']).next().unwrap_or(text);
    if is_local_host(host) {
        return format!("http://{text}");
    }
    if looks_like_domain(host) {
        return format!("https://{text}");
    }
    search_url(text)
}

pub fn search_url(query: &str) -> String {
    format!("{SEARCH_URL}{}", percent_encode(query.trim()))
}

fn is_local_host(host: &str) -> bool {
    let name = host.split(':').next().unwrap_or(host);
    if name.eq_ignore_ascii_case("localhost") || host.starts_with("[::1]") {
        return true;
    }
    // IPv4 literal, optionally with :port already stripped above.
    let parts: Vec<&str> = name.split('.').collect();
    parts.len() == 4
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.len() <= 3
                && p.chars().all(|c| c.is_ascii_digit())
                && p.parse::<u16>().map(|v| v <= 255).unwrap_or(false)
        })
}

fn looks_like_domain(host: &str) -> bool {
    let name = host.split(':').next().unwrap_or(host);
    if name.starts_with('.') || name.ends_with('.') || name.contains("..") {
        return false;
    }
    let labels: Vec<&str> = name.split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    let tld = labels[labels.len() - 1];
    // TLD: at least two letters (rules out "3.14" and version numbers).
    tld.len() >= 2
        && tld.chars().all(|c| c.is_ascii_alphabetic())
        && labels.iter().all(|l| {
            !l.is_empty()
                && l.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
}

/// Host part of a URL, for tab avatars and the address bar lock icon.
pub fn host_of(url: &str) -> String {
    let rest = url.split("://").nth(1).unwrap_or(url);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    // Drop userinfo and port: google.com@evil.com is evil.com.
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let host = if let Some(end) = authority.strip_prefix('[').and_then(|a| a.find(']')) {
        &authority[..end + 2]
    } else {
        authority.split(':').next().unwrap_or(authority)
    };
    host.trim_start_matches("www.").to_string()
}

pub fn is_secure(url: &str) -> bool {
    url.to_ascii_lowercase().starts_with("https://")
}

/// What the address bar should show for a tab (empty on the start page,
/// so the placeholder invites typing, like Chrome's new-tab page).
pub fn display_address(url: &str) -> String {
    if url == HOME_URL || url == "about:blank" {
        String::new()
    } else {
        url.to_string()
    }
}

pub fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domains_get_https() {
        assert_eq!(normalize_address("youtube.com"), "https://youtube.com");
        assert_eq!(
            normalize_address("www.kabum.com.br/produto/123"),
            "https://www.kabum.com.br/produto/123"
        );
        assert_eq!(normalize_address("github.com:443"), "https://github.com:443");
    }

    #[test]
    fn local_hosts_get_http() {
        assert_eq!(
            normalize_address("localhost:3000/app"),
            "http://localhost:3000/app"
        );
        assert_eq!(normalize_address("192.168.0.1"), "http://192.168.0.1");
    }

    #[test]
    fn searches_go_to_google() {
        assert_eq!(
            normalize_address("como trocar a senha do wifi"),
            "https://www.google.com/search?q=como%20trocar%20a%20senha%20do%20wifi"
        );
        assert_eq!(
            normalize_address("rtx 5060"),
            "https://www.google.com/search?q=rtx%205060"
        );
        // Single word and bare numbers are searches, not hosts.
        assert!(normalize_address("clima").contains("google.com/search"));
        assert!(normalize_address("3.14").contains("google.com/search"));
    }

    #[test]
    fn full_urls_pass_through() {
        assert_eq!(
            normalize_address("https://example.com/a?b=c"),
            "https://example.com/a?b=c"
        );
        assert_eq!(normalize_address("about:blank"), "about:blank");
        assert_eq!(normalize_address(""), HOME_URL);
        assert_eq!(normalize_address("  muse://inicio "), HOME_URL);
    }

    #[test]
    fn host_and_security() {
        assert_eq!(host_of("https://www.youtube.com/watch?v=1"), "youtube.com");
        assert!(is_secure("https://example.com"));
        assert!(!is_secure("http://example.com"));
        assert_eq!(display_address(HOME_URL), "");
        assert_eq!(display_address("https://a.b"), "https://a.b");
    }
    #[test]
    fn chrome_store_crx_urls() {
        let url = "https://clients2.google.com/service/update2/crx?response=redirect&x=id%3Dabcdefghijklmnopqrstuvwxyz123456%26uc";
        // ids are a-p only; the sample above has digits, so no id, but it is a store crx
        assert!(is_chrome_store_crx_url(url));
        assert_eq!(chrome_store_extension_id(url), None);
        let good = "https://clients2.google.com/service/update2/crx?x=id%3Dabcdefghijklmnopabcdefghijklmnop%26uc";
        assert_eq!(
            chrome_store_extension_id(good).as_deref(),
            Some("abcdefghijklmnopabcdefghijklmnop")
        );
        assert!(!is_chrome_store_crx_url("https://example.com/ext.crx"));
        assert!(!is_chrome_store_crx_url(
            "https://clients2.google.com/service/update2/other"
        ));
    }

    #[test]
    fn extension_id_and_crx_offset() {
        // base64 of 32 zero bytes; id must be 32 chars in a-p
        let id = extension_id_from_public_key("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=")
            .expect("valid key");
        assert_eq!(id.len(), 32);
        assert!(id.chars().all(|c| ('a'..='p').contains(&c)));
        assert_eq!(extension_id_from_public_key("!!!"), None);

        assert_eq!(crx_zip_offset(b"PK\x03\x04rest"), Some(0));
        let mut crx = b"Cr24\x03\x00\x00\x00\x10\x00\x00\x00".to_vec();
        crx.extend_from_slice(&[0u8; 16]);
        crx.extend_from_slice(b"PK\x03\x04data");
        assert_eq!(crx_zip_offset(&crx), Some(28));
        assert_eq!(crx_zip_offset(b"not a crx"), None);
        // CRX2: 16-byte preamble + 4-byte key + 2-byte signature.
        let mut crx2 = b"Cr24\x02\x00\x00\x00\x04\x00\x00\x00\x02\x00\x00\x00".to_vec();
        crx2.extend_from_slice(b"PK\x03\x04in"); // key+sig contain a fake PK
        crx2.extend_from_slice(b"PK\x03\x04real-zip");
        assert_eq!(crx_zip_offset(&crx2), Some(22));
        // Truncated / lying headers are rejected, never scanned.
        assert_eq!(crx_zip_offset(b"Cr24\x03\x00\x00\x00\xff\xff\xff\x7fPK\x03\x04"), None);
        assert_eq!(crx_zip_offset(b"Cr24\x09\x00\x00\x00\x00\x00\x00\x00PK\x03\x04"), None);
    }

    #[test]
    fn parse_extension_references() {
        let id = "fnalonmlenogoaknbeikifdbaokkhmjj";
        assert_eq!(parse_extension_reference(id).as_deref(), Some(id));
        assert_eq!(
            parse_extension_reference(&format!(
                "https://chromewebstore.google.com/detail/gerar-danfedacte/{id}?hl=pt-BR"
            ))
            .as_deref(),
            Some(id)
        );
        assert_eq!(parse_extension_reference("https://example.com/"), None);
        assert!(is_chrome_store_crx_url(
            "https://clients2.googleusercontent.com/crx/blobs/abc/fnalonmlenogoaknbeikifdbaokkhmjj.crx"
        ));
        assert!(chrome_store_crx_download_url(id).contains(id));
    }

    #[test]
    fn download_filenames() {
        assert_eq!(download_filename("https://x.com/a/b.pdf", ""), "b.pdf");
        assert_eq!(download_filename("https://x.com/", ""), "download");
        assert_eq!(
            download_filename("https://x.com/f", "relatório final.pdf"),
            "relatório final.pdf"
        );
        assert_eq!(
            download_filename("https://x.com/nota%20fiscal.xml?x=1", ""),
            "nota fiscal.xml"
        );
    }

    #[test]
    fn version_comparison() {
        assert!(version_is_newer("v1.16.0", "1.15.1"));
        assert!(version_is_newer("1.16.1", "1.16"));
        assert!(version_is_newer("v2.0.0", "1.99.99"));
        assert!(version_is_newer("v1.16.0", "1.16.0-beta.1"));
        assert!(!version_is_newer("v1.16.0", "1.16.0"));
        assert!(!version_is_newer("1.16", "1.16.0"));
        assert!(!version_is_newer("v1.15.9", "1.16.0"));
        // Garbage never counts as an update.
        assert!(!version_is_newer("", "1.16.0"));
        assert!(!version_is_newer("vX.Y.Z", "1.16.0"));
        assert!(!version_is_newer("v1..2", "1.16.0"));
        assert!(!version_is_newer("latest", "1.16.0"));
        assert_eq!(parse_version("v1.16.0"), Some(vec![1, 16, 0]));
        assert_eq!(parse_version(" 1.16 "), Some(vec![1, 16]));
        assert_eq!(parse_version(""), None);
    }

    #[test]
    fn github_repo_slug() {
        assert!(is_valid_github_repo("SEU-USUARIO/muse-browser"));
        assert!(is_valid_github_repo("leandro/muse_browser.rs"));
        assert!(!is_valid_github_repo("sem-barra"));
        assert!(!is_valid_github_repo("a/b/c"));
        assert!(!is_valid_github_repo("../etc"));
        assert!(!is_valid_github_repo("owner/repo?x=1"));
        assert!(!is_valid_github_repo("owner/ repo"));
        assert!(!is_valid_github_repo("/repo"));
        assert!(!is_valid_github_repo("owner/"));
    }

    #[test]
    fn sha256_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn blocked_store_download_url() {
        // Exact shape seen in the wild (WebView2 rewrites the host).
        let url = "https://permanently-removed.invalid/?response=redirect&os=win&arch=x64&prod=chromiumcrx&prodversion=159.0.4402.70&acceptformat=crx3,puff&x=id%3Dfnalonmlenogoaknbeikifdbaokkhmjj%26installsource%3Dondemand%26uc";
        assert!(is_chrome_store_crx_url(url));
        assert_eq!(
            parse_extension_reference(url).as_deref(),
            Some("fnalonmlenogoaknbeikifdbaokkhmjj")
        );
    }

}

/// True for Chrome Web Store .crx download URLs (the ones the store's
/// install button fetches). Only these are auto-installed; a .crx from
/// anywhere else is just a normal download.
pub fn is_chrome_store_crx_url(url: &str) -> bool {
    let host = host_of(url).to_ascii_lowercase();
    let lower = url.to_ascii_lowercase();
    // WebView2/Edge rewrites Chrome Web Store .crx downloads to
    // permanently-removed.invalid to block them; the extension id is
    // still in the query, so we can fetch the package ourselves.
    if host == "permanently-removed.invalid" {
        return chrome_store_extension_id(url).is_some();
    }
    // Exact store hosts only: any other Google subdomain (a blob a
    // user uploaded, say) must never trigger an extension install.
    matches!(
        host.as_str(),
        "clients2.google.com" | "clients2.googleusercontent.com"
    ) && (lower.contains("/crx") || lower.contains(".crx"))
}

/// Extension id embedded in a Chrome Web Store download URL, e.g.
/// `.../crx?response=redirect&x=id%3Dabcdefghijklmnopqrstuvwxyz123456%26uc`.
pub fn chrome_store_extension_id(url: &str) -> Option<String> {
    let decoded = url.replace("%3D", "=").replace("%3d", "=");
    let start = decoded.find("id=")? + 3;
    let id: String = decoded[start..]
        .chars()
        .take_while(|c| c.is_ascii_lowercase())
        .collect();
    if id.len() == 32 && id.chars().all(|c| ('a'..='p').contains(&c)) {
        Some(id)
    } else {
        None
    }
}

/// Chromium extension id derived from the manifest `key` (base64 DER
/// public key): first 16 bytes of its SHA-256, hex digits mapped to a-p.
pub fn extension_id_from_public_key(key_base64: &str) -> Option<String> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use sha2::{Digest, Sha256};
    let der = STANDARD.decode(key_base64.trim()).ok()?;
    let digest = Sha256::digest(&der);
    let mut id = String::with_capacity(32);
    for byte in &digest[..16] {
        id.push((b'a' + (byte >> 4)) as char);
        id.push((b'a' + (byte & 0x0f)) as char);
    }
    Some(id)
}

/// Offset of the ZIP payload inside a .crx file (0 for a plain .zip).
/// CRX v2/v3 prepend a `Cr24` header before the archive.
pub fn crx_zip_offset(bytes: &[u8]) -> Option<usize> {
    if bytes.starts_with(b"PK\x03\x04") {
        return Some(0);
    }
    if !bytes.starts_with(b"Cr24") || bytes.len() < 12 {
        return None;
    }
    let u32le = |at: usize| -> Option<usize> {
        bytes
            .get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    // Parse the real header instead of scanning for "PK" (which could
    // match inside the signature/proofs and land mid-archive):
    // CRX2: magic, version=2, public-key len, signature len, key, sig.
    // CRX3: magic, version=3, header len, protobuf header.
    let offset = match u32le(4)? {
        2 => 16usize.checked_add(u32le(8)?)?.checked_add(u32le(12)?)?,
        3 => 12usize.checked_add(u32le(8)?)?,
        _ => return None,
    };
    if bytes.get(offset..offset + 4) == Some(b"PK\x03\x04".as_slice()) {
        Some(offset)
    } else {
        None
    }
}

/// Extension id from a Chrome Web Store link, a raw id, or a download URL.
pub fn parse_extension_reference(input: &str) -> Option<String> {
    let text = input.trim();
    let is_id = |candidate: &str| {
        candidate.len() == 32 && candidate.chars().all(|c| ('a'..='p').contains(&c))
    };
    if is_id(text) {
        return Some(text.to_string());
    }
    if let Some(id) = chrome_store_extension_id(text) {
        return Some(id);
    }
    // https://chromewebstore.google.com/detail/<slug>/<id>[?...]
    for segment in text.split(['/', '?', '#', '&']) {
        if is_id(segment) {
            return Some(segment.to_string());
        }
    }
    None
}

/// Direct .crx download URL for a Chrome Web Store extension id.
pub fn chrome_store_crx_download_url(id: &str) -> String {
    format!(
        "https://clients2.google.com/service/update2/crx?response=redirect&prodversion=138.0.7204.49&acceptformat=crx2,crx3&x=id%3D{id}%26uc"
    )
}

/// File name for a download: the engine's suggestion when present,
/// otherwise the last URL segment, sanitized for Windows.
pub fn download_filename(url: &str, suggested: &str) -> String {
    let clean = |name: &str| -> String {
        let decoded = percent_decode(name);
        let sanitized: String = decoded
            .chars()
            .map(|c| {
                if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
                    || (c as u32) < 0x20
                    // Bidi controls used to spoof extensions (foto.jpg.exe)
                    || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                {
                    '_'
                } else {
                    c
                }
            })
            .collect();
        let name = sanitized.trim().trim_end_matches('.').to_string();
        // Windows reserved device names cannot be file names.
        let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
        if matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL"
                | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9"
                | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9"
        ) {
            format!("_{name}")
        } else {
            name
        }
    };
    let suggested = clean(suggested);
    if !suggested.is_empty() {
        return cap_filename(suggested);
    }
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let segment = path.rsplit('/').next().unwrap_or("");
    let segment = clean(segment);
    if segment.is_empty() {
        "download".to_string()
    } else {
        cap_filename(segment)
    }
}

/// Windows paths cap out around 255 chars per component; a hostile
/// or sloppy server name longer than that makes the download fail.
fn cap_filename(name: String) -> String {
    const MAX: usize = 180;
    if name.chars().count() <= MAX {
        return name;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(dot) if name.len() - dot <= 16 => (&name[..dot], &name[dot..]),
        _ => (name.as_str(), ""),
    };
    let keep = MAX - ext.chars().count();
    let truncated: String = stem.chars().take(keep).collect();
    format!("{}{}", truncated.trim_end(), ext)
}

/// Parse a release tag / version string ("v1.16.0", "1.16", "1.16.0-beta.1")
/// into numeric components. Anything non-numeric before a '-' suffix
/// makes it invalid, so a hostile or sloppy tag can never compare as
/// "newer" by accident.
pub fn parse_version(text: &str) -> Option<Vec<u64>> {
    let text = text.trim().trim_start_matches(['v', 'V']);
    let core = text.split('-').next().unwrap_or("");
    if core.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    for part in core.split('.') {
        if part.is_empty() || !part.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        parts.push(part.parse::<u64>().ok()?);
    }
    Some(parts)
}

/// True when `candidate` (a GitHub release tag) is a strictly newer
/// version than `current` (CARGO_PKG_VERSION). Missing components
/// count as zero: "1.16" == "1.16.0", "v1.16.1" > "1.16".
pub fn version_is_newer(candidate_tag: &str, current_version: &str) -> bool {
    let (Some(candidate), Some(current)) = (parse_version(candidate_tag), parse_version(current_version))
    else {
        return false;
    };
    let len = candidate.len().max(current.len());
    for i in 0..len {
        let a = candidate.get(i).copied().unwrap_or(0);
        let b = current.get(i).copied().unwrap_or(0);
        if a != b {
            return a > b;
        }
    }
    // Same numbers: the stable release is newer than its beta
    // ("v1.16.0" over an installed "1.16.0-beta.1"), never the reverse.
    !is_prerelease(candidate_tag) && is_prerelease(current_version)
}

fn is_prerelease(version: &str) -> bool {
    version.trim().trim_start_matches(['v', 'V']).contains('-')
}

/// A GitHub "owner/repo" slug safe to interpolate into the API URL:
/// exactly one slash, no traversal, only the characters GitHub allows.
pub fn is_valid_github_repo(repo: &str) -> bool {
    let Some((owner, name)) = repo.trim().split_once('/') else {
        return false;
    };
    let ok = |part: &str| {
        !part.is_empty()
            && part.len() <= 100
            && !part.starts_with(['.', '-'])
            && !part.ends_with(['.', '-'])
            && !part.contains("..")
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    ok(owner) && ok(name) && !name.contains('/')
}

/// Lowercase hex SHA-256, for verifying a downloaded update asset
/// against the release's .sha256 file.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(value) = u8::from_str_radix(&text[i + 1..i + 3], 16) {
                out.push(value);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
