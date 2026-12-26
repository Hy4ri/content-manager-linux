//! Parsing and safe handling for `acmanager://` URIs (server invites and mod links).
//!
//! Supported routes follow Content Manager (AcTools `ArgumentsHandler`):
//! - `acmanager://race/online/join?ip=<host>&httpPort=<port>[&plainPassword=...][&password=...][&car=...]`
//! - `acmanager://race/online?ip=<host>&httpPort=<port>[&port=<udp>][&car=...][&skin=...][&track=...][&plainPassword=...][&password=...]`
//! - `acmanager://install?url=<http(s)://...>[&url=...][&car=...]` (and legacy `acmanager://install/<http(s)://...>`)
//! - `acmanager://download?url=<http(s)://...>[&url=...]`
//! - `acmanager://launch`
//!
//! Encrypted Content Manager shared passwords (`password=`) are intentionally not
//! decrypted because AcTools' key lives in `AcManager.Internal`. Links carrying
//! only `password=` still open the server page and prompt the user to enter the
//! password manually.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};

const SCHEME_PREFIX: &str = "acmanager://";
/// Hard cap for direct archive downloads from `acmanager://install` links (2 GiB).
const MAX_DOWNLOAD_BYTES: u64 = 2 << 30;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(180);
const USER_AGENT: &str = concat!("cm-rs/", env!("CARGO_PKG_VERSION"));

/// Parsed target of an `acmanager://race/online/join` or `acmanager://race/online` link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerInvite {
    pub ip: String,
    pub http_port: u16,
    pub udp_port: Option<u16>,
    pub car: Option<String>,
    pub skin: Option<String>,
    pub track: Option<String>,
    /// Plaintext password from `plainPassword=`. Kept in memory only, never saved to disk.
    pub password: Option<String>,
    /// True when the link supplied only Content Manager's encrypted `password=` parameter.
    pub has_encrypted_password: bool,
}

impl ServerInvite {
    /// Returns `ip:http_port`, matching `online::Server::address` and `online::resolve`.
    pub fn address(&self) -> String {
        format!("{}:{}", self.ip, self.http_port)
    }
}

/// Supported `acmanager://` URI commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CmUri {
    JoinServer(ServerInvite),
    InstallMod {
        urls: Vec<String>,
        car: Option<String>,
    },
    Launch,
}

impl CmUri {
    /// Short human-readable description (never prints passwords).
    pub fn summary(&self) -> String {
        match self {
            Self::JoinServer(invite) => {
                let mut parts = vec![format!("join {}", invite.address())];
                if let Some(car) = &invite.car {
                    parts.push(format!("car={car}"));
                }
                if let Some(track) = &invite.track {
                    parts.push(format!("track={track}"));
                }
                if invite.password.is_some() {
                    parts.push("password=<set>".into());
                } else if invite.has_encrypted_password {
                    parts.push("password=<encrypted>".into());
                }
                parts.join(" ")
            }
            Self::InstallMod { urls, car } => match car {
                Some(car) => format!("install {} url(s) (car={car}): {}", urls.len(), urls.join(", ")),
                None => format!("install {} url(s): {}", urls.len(), urls.join(", ")),
            },
            Self::Launch => "launch".into(),
        }
    }
}

/// True when `raw` starts with `acmanager://` (ASCII case-insensitive).
pub fn is_uri(raw: &str) -> bool {
    let s = raw.trim();
    s.len() >= SCHEME_PREFIX.len()
        && s.as_bytes()[..SCHEME_PREFIX.len()].eq_ignore_ascii_case(SCHEME_PREFIX.as_bytes())
}

/// Parses an `acmanager://` URI into a validated command.
pub fn parse(raw: &str) -> Result<CmUri> {
    let trimmed = raw.trim();
    if !is_uri(trimmed) {
        bail!("expected an acmanager:// URI");
    }
    if trimmed.chars().any(char::is_control) {
        bail!("URI contains control characters");
    }
    let after_scheme = &trimmed[SCHEME_PREFIX.len()..];
    // Strip URL fragment; keep query separate from route path.
    let no_frag = after_scheme.split('#').next().unwrap_or(after_scheme);
    let (raw_path, raw_query) = match no_frag.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (no_frag, None),
    };

    let route = raw_path.trim_matches('/').to_ascii_lowercase();
    let params = raw_query.map(parse_query).unwrap_or_default();

    match route.as_str() {
        "launch" | "" => Ok(CmUri::Launch),
        "race/online/join" | "race/online" => parse_server_invite(&params).map(CmUri::JoinServer),
        "install" | "download" => {
            let mut urls = Vec::new();
            for value in get_all(&params, "url") {
                validate_http_url(&value)?;
                urls.push(value);
            }
            if urls.is_empty() {
                bail!("mod link is missing a url parameter");
            }
            Ok(CmUri::InstallMod {
                urls,
                car: get_non_empty(&params, "car"),
            })
        }
        _ if route.starts_with("install/") => {
            // Legacy Content Manager form: acmanager://install/<http(s)://...>
            let raw_target = raw_path
                .trim_start_matches('/')
                .split_once('/')
                .map(|(_, rest)| rest)
                .unwrap_or_default();
            let full_target = match raw_query {
                Some(q) => format!("{raw_target}?{q}"),
                None => raw_target.to_owned(),
            };
            let decoded = percent_decode(&full_target, false);
            let candidate = if is_http_url(&decoded) {
                decoded
            } else {
                full_target
            };
            validate_http_url(&candidate)?;
            Ok(CmUri::InstallMod {
                urls: vec![candidate],
                car: None,
            })
        }
        other => bail!("unsupported acmanager:// command: {other}"),
    }
}

fn parse_server_invite(params: &[(String, String)]) -> Result<ServerInvite> {
    let raw_ip = get_non_empty(params, "ip")
        .context("server invite link is missing the ip parameter")?;
    let raw_http_port = get_non_empty(params, "httpPort");

    let (ip, http_port) = match raw_http_port {
        Some(p) => (raw_ip, parse_port(&p, "httpPort")?),
        None => match raw_ip.rsplit_once(':') {
            Some((host, port)) => (host.to_owned(), parse_port(port, "httpPort")?),
            None => bail!("server invite link is missing the httpPort parameter"),
        },
    };
    validate_host(&ip)?;

    let udp_port = get_non_empty(params, "port")
        .map(|p| parse_port(&p, "port"))
        .transpose()?;
    let password = get_non_empty(params, "plainPassword");
    let has_encrypted_password = password.is_none() && get_non_empty(params, "password").is_some();

    Ok(ServerInvite {
        ip,
        http_port,
        udp_port,
        car: get_non_empty(params, "car"),
        skin: get_non_empty(params, "skin"),
        track: get_non_empty(params, "track"),
        password,
        has_encrypted_password,
    })
}

fn parse_port(raw: &str, name: &str) -> Result<u16> {
    let port: u16 = raw
        .trim()
        .parse()
        .with_context(|| format!("invalid {name} port: {raw}"))?;
    if port == 0 {
        bail!("{name} must be between 1 and 65535");
    }
    Ok(port)
}

fn validate_host(host: &str) -> Result<()> {
    let h = host.trim();
    if h.is_empty()
        || h.chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '/' | '?' | '#' | '@'))
    {
        bail!("invalid server host: {host}");
    }
    Ok(())
}

fn is_http_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

fn validate_http_url(url: &str) -> Result<()> {
    let u = url.trim();
    if !is_http_url(u) {
        bail!("only http:// and https:// mod links are supported");
    }
    if u.chars().any(char::is_control) {
        bail!("mod link contains control characters");
    }
    let after_scheme = u.split_once("://").map(|(_, r)| r).unwrap_or_default();
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    if authority.trim().is_empty() {
        bail!("mod link is missing a host");
    }
    Ok(())
}

fn parse_query(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| match pair.split_once('=') {
            Some((k, v)) => (percent_decode(k, true), percent_decode(v, true)),
            None => (percent_decode(pair, true), String::new()),
        })
        .collect()
}

fn percent_decode(input: &str, plus_as_space: bool) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' if plus_as_space => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn get_non_empty(params: &[(String, String)], key: &str) -> Option<String> {
    params
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

fn get_all(params: &[(String, String)], key: &str) -> Vec<String> {
    params
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .collect()
}

// ---------- direct mod download ----------

/// Result of attempting a direct HTTP download for an `acmanager://install` URL.
#[derive(Debug, Clone)]
pub enum DownloadOutcome {
    Downloaded { path: PathBuf, filename: String },
    /// The server returned HTML or a non-archive payload; open the URL in the browser instead.
    NeedsBrowser,
}

/// True when the URL path ends with a supported mod archive extension (`.zip`, `.7z`, `.rar`).
pub fn looks_like_archive_url(url: &str) -> bool {
    let base = url.split(['?', '#']).next().unwrap_or(url);
    archive_ext(base).is_some()
}

fn archive_ext(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".zip") {
        Some("zip")
    } else if lower.ends_with(".7z") {
        Some("7z")
    } else if lower.ends_with(".rar") {
        Some("rar")
    } else {
        None
    }
}

fn detect_archive_magic(head: &[u8]) -> Option<&'static str> {
    if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") || head.starts_with(b"PK\x07\x08") {
        Some("zip")
    } else if head.starts_with(b"7z\xBC\xAF\x27\x1C") {
        Some("7z")
    } else if head.starts_with(b"Rar!\x1A\x07") {
        Some("rar")
    } else {
        None
    }
}

fn filename_from_disposition(header: &str) -> Option<String> {
    for part in header.split(';').map(str::trim) {
        let lower = part.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("filename*=") {
            let offset = part.len() - rest.len();
            let raw = part[offset..].trim().trim_matches('"');
            let value = raw.split("''").nth(1).unwrap_or(raw);
            let decoded = percent_decode(value, false);
            if !decoded.trim().is_empty() {
                return Some(decoded);
            }
        }
    }
    for part in header.split(';').map(str::trim) {
        let lower = part.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("filename=") {
            let offset = part.len() - rest.len();
            let raw = part[offset..].trim().trim_matches('"');
            if !raw.trim().is_empty() {
                return Some(raw.to_owned());
            }
        }
    }
    None
}

fn filename_from_url(url: &str) -> String {
    let base = url.split(['?', '#']).next().unwrap_or(url);
    let tail = base.rsplit('/').next().unwrap_or("mod.zip");
    let decoded = percent_decode(tail, false);
    if decoded.trim().is_empty() {
        "mod.zip".into()
    } else {
        decoded
    }
}

/// Downloads a direct mod archive URL to a destination chosen by `make_dest`.
/// Returns `NeedsBrowser` when the server responds with HTML or non-archive bytes
/// so callers can seamlessly fall back to the embedded CEF browser.
pub fn download_archive<F>(url: &str, make_dest: F) -> Result<DownloadOutcome>
where
    F: FnOnce(&str) -> Result<PathBuf>,
{
    validate_http_url(url)?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .user_agent(USER_AGENT)
        .timeout_global(Some(DOWNLOAD_TIMEOUT))
        .build()
        .into();
    let mut response = agent
        .get(url)
        .call()
        .with_context(|| format!("requesting {url}"))?;

    if let Some(ct) = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
    {
        let lower = ct.to_ascii_lowercase();
        if lower.contains("text/html") || lower.contains("application/xhtml") {
            return Ok(DownloadOutcome::NeedsBrowser);
        }
    }

    let mut filename = response
        .headers()
        .get("content-disposition")
        .and_then(|v| v.to_str().ok())
        .and_then(filename_from_disposition)
        .unwrap_or_else(|| filename_from_url(url));

    let mut reader = response.body_mut().as_reader();
    let mut head = [0u8; 8];
    let mut head_len = 0;
    while head_len < head.len() {
        let n = reader
            .read(&mut head[head_len..])
            .context("reading download stream")?;
        if n == 0 {
            break;
        }
        head_len += n;
    }
    let Some(magic_ext) = detect_archive_magic(&head[..head_len]) else {
        return Ok(DownloadOutcome::NeedsBrowser);
    };
    if archive_ext(&filename).is_none() {
        filename = format!("{filename}.{magic_ext}");
    }

    let dest = make_dest(&filename)?;
    let write_res = (|| -> Result<()> {
        let mut file = File::create(&dest)
            .with_context(|| format!("creating {}", dest.display()))?;
        file.write_all(&head[..head_len])?;
        let mut total = head_len as u64;
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = reader.read(&mut buf).context("reading download stream")?;
            if n == 0 {
                break;
            }
            total = total.saturating_add(n as u64);
            if total > MAX_DOWNLOAD_BYTES {
                bail!("mod archive exceeds the 2 GiB safety limit");
            }
            file.write_all(&buf[..n])?;
        }
        file.flush()?;
        Ok(())
    })();

    if let Err(e) = write_res {
        remove_partial(&dest);
        return Err(e);
    }

    Ok(DownloadOutcome::Downloaded {
        path: dest,
        filename,
    })
}

fn remove_partial(path: &Path) {
    let _ = std::fs::remove_file(path);
    if let Some(parent) = path.parent() {
        let _ = std::fs::remove_dir(parent);
    }
}
