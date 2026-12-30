//! Official Custom Shaders Patch release manifest, changelogs, and archive downloader.
//!
//! Fetches the public version listing and archives from `https://acstuff.club/patch/`
//! without redistributing any CSP binaries. Downloaded archives are cached locally
//! under the user's cache directory so switching versions avoids re-downloading.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

/// Official CSP downloads page and manifest source.
pub const CSP_PATCH_URL: &str = "https://acstuff.club/patch/";

const USER_AGENT: &str = concat!("cm-rs/", env!("CARGO_PKG_VERSION"));
const MANIFEST_TIMEOUT: Duration = Duration::from_secs(15);
const INFO_TIMEOUT: Duration = Duration::from_secs(15);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const MANIFEST_LIMIT: u64 = 2 * 1024 * 1024;
const INFO_LIMIT: u64 = 512 * 1024;
const MAX_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;
const ALLOWED_HOSTS: &[&str] = &["acstuff.club", "acstuff.ru"];

/// Stability tag assigned to a CSP release on `acstuff.club/patch/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReleaseTag {
    Recommended,
    Tested,
    Untested,
    RelativelyFunctional,
    NotRecommended,
    Buggy,
    Other(String),
}

impl ReleaseTag {
    pub fn parse(raw: &str) -> Self {
        let norm = raw.trim().to_ascii_lowercase();
        match norm.as_str() {
            "recommended" => Self::Recommended,
            "tested" => Self::Tested,
            "untested" => Self::Untested,
            "relatively functional" => Self::RelativelyFunctional,
            "not recommended" => Self::NotRecommended,
            "buggy" => Self::Buggy,
            "" => Self::Untested,
            _ => Self::Other(raw.trim().to_owned()),
        }
    }

    pub fn label(&self) -> &str {
        match self {
            Self::Recommended => "Recommended",
            Self::Tested => "Tested",
            Self::Untested => "Untested",
            Self::RelativelyFunctional => "Relatively functional",
            Self::NotRecommended => "Not recommended",
            Self::Buggy => "Buggy",
            Self::Other(s) => s.as_str(),
        }
    }

    pub fn is_caution(&self) -> bool {
        matches!(self, Self::Buggy | Self::NotRecommended)
    }
}

/// One public CSP version from the official release manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CspRelease {
    pub version: String,
    pub size_text: String,
    pub size_bytes: Option<u64>,
    pub tag: ReleaseTag,
    pub is_recommended: bool,
    pub is_latest: bool,
    pub download_url: String,
    pub info_url: String,
}

impl CspRelease {
    /// True if a validated archive for this release is already cached locally.
    pub fn is_cached(&self) -> bool {
        is_release_cached(&self.version)
    }
}

/// Parsed snapshot of the official CSP release listing (newest version first).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CspManifest {
    pub fetched_at: u64,
    pub recommended_version: Option<String>,
    pub latest_version: Option<String>,
    pub releases: Vec<CspRelease>,
}

/// Detailed release metadata from `https://acstuff.club/patch/?info=<version>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CspReleaseInfo {
    pub version: String,
    pub build: Option<u32>,
    pub size_text: Option<String>,
    pub changelog: Vec<String>,
}

/// Byte progress reported while downloading a CSP release archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadProgress {
    pub downloaded: u64,
    pub total: Option<u64>,
}

/// Rejects malformed version strings before placing them in URLs or cache paths.
pub fn validate_version(version: &str) -> Result<()> {
    if version.is_empty() || version.len() > 32 {
        bail!("invalid CSP version {version:?}");
    }
    if version.contains("..") {
        bail!("invalid CSP version {version:?}");
    }
    let bytes = version.as_bytes();
    if !bytes[0].is_ascii_digit() {
        bail!("invalid CSP version {version:?}");
    }
    if !version
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    {
        bail!("invalid CSP version {version:?}");
    }
    Ok(())
}

/// Returns the local cache path for a downloaded CSP release archive.
pub fn cached_archive_path(version: &str) -> Result<PathBuf> {
    validate_version(version)?;
    let base = dirs::cache_dir().context("cannot resolve local cache directory")?;
    Ok(base
        .join("cm-rs")
        .join("csp-archives")
        .join(format!("lights-patch-v{version}.zip")))
}

/// True if a non-empty cached archive exists for `version`.
pub fn is_release_cached(version: &str) -> bool {
    let Ok(path) = cached_archive_path(version) else {
        return false;
    };
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > 1024)
}

/// Lists all CSP version strings that currently have a non-empty archive in the local cache.
pub fn list_cached_versions() -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    let Some(base) = dirs::cache_dir() else {
        return out;
    };
    let dir = base.join("cm-rs").join("csp-archives");
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() > 1024) {
            continue;
        }
        let name = entry.file_name();
        let Some(s) = name.to_str() else {
            continue;
        };
        if let Some(ver) = s
            .strip_prefix("lights-patch-v")
            .and_then(|rest| rest.strip_suffix(".zip"))
            && validate_version(ver).is_ok()
        {
            out.insert(ver.to_owned());
        }
    }
    out
}

fn manifest_cache_path() -> Option<PathBuf> {
    Some(dirs::cache_dir()?.join("cm-rs").join("csp-manifest.json"))
}

/// Loads the last successfully fetched CSP manifest from disk cache, if present.
pub fn load_cached_manifest() -> Option<CspManifest> {
    let path = manifest_cache_path()?;
    let text = fs::read_to_string(path).ok()?;
    let manifest: CspManifest = serde_json::from_str(&text).ok()?;
    if manifest.releases.is_empty() {
        return None;
    }
    Some(manifest)
}

fn save_cached_manifest(manifest: &CspManifest) {
    let Some(path) = manifest_cache_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(manifest) {
        let tmp = path.with_extension("json.tmp");
        if fs::write(&tmp, json).is_ok() {
            let _ = fs::rename(&tmp, &path);
        }
    }
}

/// Fetches the official CSP release listing from `https://acstuff.club/patch/`.
pub fn fetch_manifest() -> Result<CspManifest> {
    let html = get_allowed_text(CSP_PATCH_URL, MANIFEST_TIMEOUT, MANIFEST_LIMIT)?;
    let manifest = parse_manifest_html(&html, now_unix_secs())?;
    save_cached_manifest(&manifest);
    Ok(manifest)
}

/// Fetches build number and changelog bullets for a specific version.
pub fn fetch_release_info(version: &str) -> Result<CspReleaseInfo> {
    validate_version(version)?;
    let url = format!("{CSP_PATCH_URL}?info={version}");
    let html = get_allowed_text(&url, INFO_TIMEOUT, INFO_LIMIT)?;
    Ok(parse_release_info_html(version, &html))
}

/// Downloads `version` into the local archive cache (or reuses an already-valid
/// cached archive) and returns `(archive_path, from_cache)`.
pub fn download_release<F>(
    version: &str,
    expected_size: Option<u64>,
    mut on_progress: F,
) -> Result<(PathBuf, bool)>
where
    F: FnMut(DownloadProgress),
{
    validate_version(version)?;
    let dest = cached_archive_path(version)?;
    if dest.is_file() {
        if verify_csp_zip(&dest).is_ok() {
            let len = fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
            on_progress(DownloadProgress {
                downloaded: len,
                total: Some(len),
            });
            return Ok((dest, true));
        }
        let _ = fs::remove_file(&dest);
    }

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("creating cache directory {}", parent.display()))?;
    }

    let url = format!("{CSP_PATCH_URL}?get={version}");
    let mut response = get_allowed_response(&url, DOWNLOAD_TIMEOUT)?;

    if let Some(ct) = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
    {
        let lower = ct.to_ascii_lowercase();
        if lower.contains("text/html") || lower.contains("application/xhtml") {
            bail!("server returned an HTML page instead of a CSP zip for v{version}");
        }
    }

    let content_len = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|&n| n > 0);
    if let Some(len) = content_len
        && len > MAX_ARCHIVE_BYTES
    {
        bail!("CSP archive exceeds the 512 MiB safety limit ({len} bytes)");
    }
    let total_est = content_len.or(expected_size);

    let part_path = dest.with_extension(format!("zip.part.{}", std::process::id()));
    let write_res = (|| -> Result<()> {
        let mut reader = response.body_mut().as_reader();
        let mut head = [0u8; 4];
        let mut head_len = 0usize;
        while head_len < head.len() {
            let n = reader
                .read(&mut head[head_len..])
                .context("reading CSP download stream")?;
            if n == 0 {
                break;
            }
            head_len += n;
        }
        if head_len < 4 || &head[..4] != b"PK\x03\x04" {
            bail!("downloaded payload for CSP v{version} is not a valid zip archive");
        }

        let mut file = File::create(&part_path)
            .with_context(|| format!("creating {}", part_path.display()))?;
        file.write_all(&head)?;

        let mut downloaded = head_len as u64;
        let mut last_reported = 0u64;
        on_progress(DownloadProgress {
            downloaded,
            total: total_est,
        });

        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = reader
                .read(&mut buf)
                .context("reading CSP download stream")?;
            if n == 0 {
                break;
            }
            downloaded = downloaded.saturating_add(n as u64);
            if downloaded > MAX_ARCHIVE_BYTES {
                bail!("CSP archive exceeds the 512 MiB safety limit");
            }
            file.write_all(&buf[..n])?;
            if downloaded.saturating_sub(last_reported) >= 128 * 1024 {
                last_reported = downloaded;
                on_progress(DownloadProgress {
                    downloaded,
                    total: total_est.map(|t| t.max(downloaded)),
                });
            }
        }
        file.flush()?;
        drop(file);

        verify_csp_zip(&part_path)
            .with_context(|| format!("downloaded archive for CSP v{version} failed validation"))?;
        on_progress(DownloadProgress {
            downloaded,
            total: Some(downloaded),
        });
        fs::rename(&part_path, &dest)
            .with_context(|| format!("moving downloaded archive to {}", dest.display()))?;
        Ok(())
    })();

    if let Err(e) = write_res {
        let _ = fs::remove_file(&part_path);
        return Err(e);
    }

    Ok((dest, false))
}

/// Verifies that a zip archive opens cleanly and contains CSP's core files
/// (`dwrite.dll` and `extension/config/data_manifest.ini`).
pub fn verify_csp_zip(path: &Path) -> Result<()> {
    let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut zip =
        zip::ZipArchive::new(file).with_context(|| format!("reading zip {}", path.display()))?;
    let mut has_dwrite = false;
    let mut has_manifest = false;
    for i in 0..zip.len() {
        let entry = zip.by_index_raw(i).context("reading zip directory entry")?;
        let norm = entry.name().replace('\\', "/");
        let trimmed = norm.trim_start_matches("./");
        if trimmed.eq_ignore_ascii_case("dwrite.dll")
            || trimmed
                .rsplit_once('/')
                .is_some_and(|(dir, f)| !dir.contains('/') && f.eq_ignore_ascii_case("dwrite.dll"))
        {
            has_dwrite = true;
        }
        if trimmed.eq_ignore_ascii_case("extension/config/data_manifest.ini")
            || trimmed.to_ascii_lowercase().ends_with("/extension/config/data_manifest.ini")
        {
            has_manifest = true;
        }
        if has_dwrite && has_manifest {
            return Ok(());
        }
    }
    bail!("zip does not contain dwrite.dll and extension/config/data_manifest.ini")
}

/// Parses the public `https://acstuff.club/patch/` HTML page into a release manifest.
pub fn parse_manifest_html(html: &str, fetched_at: u64) -> Result<CspManifest> {
    let mut recommended_version: Option<String> = None;
    let mut latest_version: Option<String> = None;

    // 1. Parse the `#get` block for explicit recommended & latest markers.
    if let Some(get_block) = slice_between(html, r#"id="get""#, "</div>") {
        for li in split_tag_blocks(get_block, "li") {
            let Some(ver) = extract_attr_param(li, "href", "?get=") else {
                continue;
            };
            if validate_version(&ver).is_err() {
                continue;
            }
            let lower = strip_tags(li).to_ascii_lowercase();
            if lower.contains("recommended") && recommended_version.is_none() {
                recommended_version = Some(ver);
            } else if lower.contains("latest") && latest_version.is_none() {
                latest_version = Some(ver);
            }
        }
    }

    // 2. Parse `<ul class="previous-versions"...>...</ul>` (oldest-first in HTML, reversed in CSS).
    let mut releases = Vec::new();
    if let Some(ul_block) = slice_after_tag_containing(html, "<ul", "previous-versions", "</ul>") {
        for li in split_tag_blocks(ul_block, "li") {
            let Some(ver) = extract_attr_param(li, "href", "?info=") else {
                continue;
            };
            if validate_version(&ver).is_err() {
                continue;
            }
            let tag_raw = slice_after_tag_containing(li, "<span", "tag", "</span>")
                .map(strip_tags)
                .unwrap_or_default();
            let tag = ReleaseTag::parse(&tag_raw);

            let plain = strip_tags(li);
            let size_text = extract_size_from_parens(&plain).unwrap_or_default();
            let size_bytes = parse_size_bytes(&size_text);

            let is_recommended = recommended_version.as_deref() == Some(ver.as_str())
                || tag == ReleaseTag::Recommended;
            let is_latest = latest_version.as_deref() == Some(ver.as_str());

            releases.push(CspRelease {
                download_url: format!("{CSP_PATCH_URL}?get={ver}"),
                info_url: format!("{CSP_PATCH_URL}?info={ver}"),
                version: ver,
                size_text,
                size_bytes,
                tag,
                is_recommended,
                is_latest,
            });
        }
    }

    // Reverse to match the visual newest-first ordering on acstuff.club/patch/.
    releases.reverse();

    // Ensure versions from `#get` are always present even if omitted from `previous-versions`.
    for (ver_opt, is_rec, is_lat) in [
        (latest_version.as_deref(), false, true),
        (recommended_version.as_deref(), true, false),
    ] {
        if let Some(ver) = ver_opt
            && !releases.iter().any(|r| r.version == ver)
        {
            releases.insert(
                0,
                CspRelease {
                    download_url: format!("{CSP_PATCH_URL}?get={ver}"),
                    info_url: format!("{CSP_PATCH_URL}?info={ver}"),
                    version: ver.to_owned(),
                    size_text: String::new(),
                    size_bytes: None,
                    tag: if is_rec {
                        ReleaseTag::Recommended
                    } else {
                        ReleaseTag::Untested
                    },
                    is_recommended: is_rec,
                    is_latest: is_lat,
                },
            );
        }
    }

    if releases.is_empty() {
        bail!("couldn't find any CSP versions on {CSP_PATCH_URL}");
    }

    if latest_version.is_none() {
        latest_version = Some(releases[0].version.clone());
        releases[0].is_latest = true;
    }
    if recommended_version.is_none() {
        recommended_version = releases
            .iter()
            .find(|r| r.is_recommended)
            .map(|r| r.version.clone());
    }

    Ok(CspManifest {
        fetched_at,
        recommended_version,
        latest_version,
        releases,
    })
}

/// Parses `https://acstuff.club/patch/?info=<version>` HTML for build id and changelog.
pub fn parse_release_info_html(version: &str, html: &str) -> CspReleaseInfo {
    let mut build = None;
    let mut size_text = None;

    // Header metadata list appears before `<div class="changelog`.
    let meta_part = html
        .find("class=\"changelog")
        .map(|i| &html[..i])
        .unwrap_or(html);
    for li in split_tag_blocks(meta_part, "li") {
        let text = collapse_ws(&html_unescape(&strip_tags(li)));
        if let Some(rest) = text.strip_prefix("Version ID:") {
            if let Ok(n) = rest.trim().parse::<u32>() {
                build = Some(n);
            }
        } else if let Some(rest) = text.strip_prefix("Size:") {
            let trimmed = rest.trim();
            if !trimmed.is_empty() {
                size_text = Some(trimmed.to_owned());
            }
        }
    }

    let mut changelog = Vec::new();
    if let Some(block) = slice_after_tag_containing(html, "<div", "changelog", "</div>") {
        parse_changelog_lines(block, &mut changelog);
    }

    CspReleaseInfo {
        version: version.to_owned(),
        build,
        size_text,
        changelog,
    }
}

fn parse_changelog_lines(block: &str, out: &mut Vec<String>) {
    // Walk `<p>...</p>` headings and `<li>` entries in document order, keeping nested lists readable.
    let mut rest = block;
    while !rest.is_empty() {
        let next_p = find_tag_start(rest, "p");
        let next_li = find_tag_start(rest, "li");
        match (next_p, next_li) {
            (Some(pi), Some(li)) if pi < li => {
                rest = &rest[pi..];
                let Some(gt) = rest.find('>') else { break };
                let after = &rest[gt + 1..];
                if let Some(end) = after.to_ascii_lowercase().find("</p>") {
                    let heading = collapse_ws(&html_unescape(&strip_tags(&after[..end])));
                    if !heading.is_empty() {
                        out.push(heading);
                    }
                    rest = &after[end + 4..];
                } else {
                    break;
                }
            }
            (_, Some(li)) => {
                rest = &rest[li..];
                let Some(gt) = rest.find('>') else { break };
                let after = &rest[gt + 1..];
                // Stop before a nested `<ul>` or closing `</li>` so parent + child items both appear cleanly.
                let lower = after.to_ascii_lowercase();
                let end_li = lower.find("</li>");
                let nested_ul = find_tag_start(after, "ul");
                let (chunk, advance) = match (nested_ul, end_li) {
                    (Some(u), Some(e)) if u < e => (&after[..u], u),
                    (_, Some(e)) => (&after[..e], e + 5),
                    _ => break,
                };
                let item = collapse_ws(&html_unescape(&strip_tags(chunk)));
                if !item.is_empty() {
                    out.push(format!("• {item}"));
                }
                rest = &after[advance..];
            }
            (Some(pi), None) => {
                rest = &rest[pi..];
                let Some(gt) = rest.find('>') else { break };
                let after = &rest[gt + 1..];
                if let Some(end) = after.to_ascii_lowercase().find("</p>") {
                    let heading = collapse_ws(&html_unescape(&strip_tags(&after[..end])));
                    if !heading.is_empty() {
                        out.push(heading);
                    }
                    rest = &after[end + 4..];
                } else {
                    break;
                }
            }
            (None, None) => break,
        }
    }
}

fn find_tag_start(s: &str, tag: &str) -> Option<usize> {
    let lower = s.to_ascii_lowercase();
    let needle = format!("<{tag}");
    let mut offset = 0;
    while let Some(pos) = lower[offset..].find(&needle) {
        let abs = offset + pos;
        let after = lower.as_bytes().get(abs + needle.len()).copied();
        if matches!(after, Some(b'>' | b' ' | b'\t' | b'\r' | b'\n' | b'/')) {
            return Some(abs);
        }
        offset = abs + needle.len();
    }
    None
}

fn get_allowed_text(url: &str, timeout: Duration, limit: u64) -> Result<String> {
    let mut resp = get_allowed_response(url, timeout)?;
    resp.body_mut()
        .with_config()
        .limit(limit)
        .read_to_string()
        .with_context(|| format!("reading {url}"))
}

fn get_allowed_response(
    initial_url: &str,
    timeout: Duration,
) -> Result<ureq::http::Response<ureq::Body>> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .user_agent(USER_AGENT)
        .timeout_global(Some(timeout))
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .into();

    let mut current = initial_url.to_owned();
    for _ in 0..=MAX_REDIRECTS {
        validate_allowed_https_url(&current)?;
        let resp = agent
            .get(&current)
            .call()
            .with_context(|| format!("requesting {current}"))?;
        let status = resp.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let Some(loc) = resp
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
            else {
                bail!("redirect without Location header from {current}");
            };
            current = resolve_redirect(&current, loc)?;
            continue;
        }
        if !(200..300).contains(&status) {
            bail!("HTTP {status} from {current}");
        }
        return Ok(resp);
    }
    bail!("too many redirects while requesting {initial_url}")
}

fn validate_allowed_https_url(url: &str) -> Result<()> {
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| anyhow::anyhow!("refusing non-HTTPS URL {url:?}"))?;
    let host_port = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host_port.contains('@') {
        bail!("refusing URL with userinfo {url:?}");
    }
    let host = host_port
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let allowed = ALLOWED_HOSTS
        .iter()
        .any(|h| host == *h || host.ends_with(&format!(".{h}")));
    if !allowed {
        bail!("refusing untrusted CSP host {host:?}");
    }
    Ok(())
}

fn resolve_redirect(base: &str, location: &str) -> Result<String> {
    let loc = location.trim();
    if loc.starts_with("https://") {
        return Ok(loc.to_owned());
    }
    if loc.starts_with("http://") {
        bail!("refusing insecure redirect to {loc:?}");
    }
    if loc.starts_with("//") {
        return Ok(format!("https:{loc}"));
    }
    let after_scheme = base
        .strip_prefix("https://")
        .ok_or_else(|| anyhow::anyhow!("invalid base URL {base:?}"))?;
    let origin_end = after_scheme.find('/').unwrap_or(after_scheme.len());
    let origin = &base[..8 + origin_end];
    if loc.starts_with('/') {
        Ok(format!("{origin}{loc}"))
    } else if loc.starts_with('?') {
        let base_no_q = base.split('?').next().unwrap_or(base);
        Ok(format!("{base_no_q}{loc}"))
    } else {
        let dir = base
            .split('?')
            .next()
            .unwrap_or(base)
            .rsplit_once('/')
            .map(|(d, _)| d)
            .unwrap_or(origin);
        Ok(format!("{dir}/{loc}"))
    }
}

fn slice_between<'a>(haystack: &'a str, start_marker: &str, end_marker: &str) -> Option<&'a str> {
    let start = haystack.find(start_marker)? + start_marker.len();
    let rest = &haystack[start..];
    let end = rest.find(end_marker)?;
    Some(&rest[..end])
}

fn slice_after_tag_containing<'a>(
    haystack: &'a str,
    open_prefix: &str,
    attr_needle: &str,
    close_tag: &str,
) -> Option<&'a str> {
    let mut offset = 0;
    while let Some(pos) = haystack[offset..].find(open_prefix) {
        let tag_start = offset + pos;
        let gt = haystack[tag_start..].find('>')? + tag_start;
        let open_tag = &haystack[tag_start..=gt];
        if open_tag.contains(attr_needle) {
            let inner = &haystack[gt + 1..];
            let end = inner.find(close_tag)?;
            return Some(&inner[..end]);
        }
        offset = gt + 1;
    }
    None
}

fn split_tag_blocks<'a>(html: &'a str, tag: &str) -> Vec<&'a str> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find(&open) {
        let after_open = &rest[start + open.len()..];
        let Some(gt) = after_open.find('>') else {
            break;
        };
        let body = &after_open[gt + 1..];
        let Some(end) = body.find(&close) else {
            break;
        };
        out.push(&body[..end]);
        rest = &body[end + close.len()..];
    }
    out
}

fn extract_attr_param(fragment: &str, attr: &str, param_prefix: &str) -> Option<String> {
    let needle = format!("{attr}=\"");
    let mut rest = fragment;
    while let Some(pos) = rest.find(&needle) {
        let after = &rest[pos + needle.len()..];
        let end = after.find('"')?;
        let val = &after[..end];
        if let Some(p) = val.find(param_prefix) {
            let raw = &val[p + param_prefix.len()..];
            let trimmed = raw.split(['&', '#']).next().unwrap_or(raw).trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
        rest = &after[end + 1..];
    }
    None
}

fn extract_size_from_parens(plain: &str) -> Option<String> {
    let open = plain.find('(')?;
    let close = plain[open + 1..].find(')')? + open + 1;
    let inside = &plain[open + 1..close];
    let first = inside.split(',').next()?.trim();
    if first.ends_with("MB") || first.ends_with("KB") || first.ends_with("GB") {
        Some(first.to_owned())
    } else {
        None
    }
}

fn parse_size_bytes(size_text: &str) -> Option<u64> {
    let mut parts = size_text.split_whitespace();
    let num: f64 = parts.next()?.parse().ok()?;
    let unit = parts.next()?.to_ascii_uppercase();
    let mult = match unit.as_str() {
        "B" => 1.0,
        "KB" | "KIB" => 1024.0,
        "MB" | "MIB" => 1024.0 * 1024.0,
        "GB" | "GIB" => 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    if num.is_finite() && num > 0.0 {
        Some((num * mult) as u64)
    } else {
        None
    }
}

fn strip_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn html_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.char_indices().peekable();
    while let Some((i, ch)) = chars.next() {
        if ch == '&'
            && let Some(semi_rel) = s[i + 1..].find(';')
            && semi_rel <= 12
        {
            let entity = &s[i + 1..i + 1 + semi_rel];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                "ndash" => Some('–'),
                "mdash" => Some('-'),
                "rsquo" => Some('\''),
                "lsquo" => Some('\''),
                "rdquo" => Some('"'),
                "ldquo" => Some('"'),
                "hellip" => Some('…'),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => entity[1..]
                    .parse::<u32>()
                    .ok()
                    .and_then(char::from_u32),
                _ => None,
            };
            if let Some(c) = decoded {
                out.push(c);
                let skip_to = i + 1 + semi_rel + 1;
                while let Some(&(idx, _)) = chars.peek() {
                    if idx < skip_to {
                        chars.next();
                    } else {
                        break;
                    }
                }
                continue;
            }
        }
        out.push(ch);
    }
    out
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::write::SimpleFileOptions;

    fn make_zip(dir: &Path, name: &str, entries: &[(&str, &[u8])]) -> PathBuf {
        let path = dir.join(name);
        let file = File::create(&path).unwrap();
        let mut zw = zip::ZipWriter::new(file);
        let opts = SimpleFileOptions::default();
        for (entry_name, bytes) in entries {
            zw.start_file(*entry_name, opts).unwrap();
            zw.write_all(bytes).unwrap();
        }
        zw.finish().unwrap();
        path
    }

    #[test]
    fn validate_version_accepts_normal_and_rejects_injection() {
        for ok in ["0.2.11", "0.3.1", "0.2.4-preview1", "1.0.0_rc2"] {
            assert!(validate_version(ok).is_ok(), "should accept {ok}");
        }
        for bad in [
            "",
            ".0.2.11",
            "-0.2.11",
            "../0.2.11",
            "0.2.11/foo",
            "0.2.11&x=1",
            "0.2.11?x=1",
            "0.2.11 ",
            "0.2..11",
            "0.1234567890123456789012345678901234567890",
        ] {
            assert!(validate_version(bad).is_err(), "should reject {bad:?}");
        }
    }

    #[test]
    fn allowed_https_url_enforces_official_host_allowlist() {
        for ok in [
            "https://acstuff.club/patch/",
            "https://acstuff.club/patch/?get=0.2.11",
            "https://cdn.acstuff.club/files/lights-patch.zip",
            "https://acstuff.ru/patch/?get=0.2.11",
            "https://ACSTUFF.CLUB/patch/",
        ] {
            assert!(validate_allowed_https_url(ok).is_ok(), "should allow {ok}");
        }
        for bad in [
            "http://acstuff.club/patch/",
            "https://evil-acstuff.club/patch/",
            "https://acstuff.club.evil.com/patch/",
            "https://example.com/lights-patch.zip",
            "https://user@acstuff.club/patch/",
            "file:///etc/passwd",
        ] {
            assert!(validate_allowed_https_url(bad).is_err(), "should block {bad}");
        }

        assert_eq!(
            resolve_redirect("https://acstuff.club/patch/?get=0.2.11", "/files/csp.zip").unwrap(),
            "https://acstuff.club/files/csp.zip"
        );
        assert_eq!(
            resolve_redirect("https://acstuff.club/patch/?get=0.2.11", "cdn/csp.zip").unwrap(),
            "https://acstuff.club/patch/cdn/csp.zip"
        );
        assert_eq!(
            resolve_redirect("https://acstuff.club/patch/", "//cdn.acstuff.ru/a.zip").unwrap(),
            "https://cdn.acstuff.ru/a.zip"
        );
    }

    #[test]
    fn parse_manifest_html_extracts_releases_in_newest_first_order() {
        let html = r#"
        <div id="get">
          <ul>
            <li><a href="?get=0.2.11">Download recommended version (0.2.11)</a></li>
            <li><a href="?get=0.3.1">Download latest version (0.3.1)</a></li>
          </ul>
        </div>
        <ul class="previous-versions">
          <li><a href="?info=0.1.79">0.1.79</a> <span class="tag">Tested</span> (98.5 MB)</li>
          <li><a href="?info=0.2.11">0.2.11</a> <span class="tag">Recommended</span> (119.12 MB)</li>
          <li><a href="?info=0.3.0">0.3.0</a> <span class="tag">Buggy</span> (140.58 MB)</li>
          <li><a href="?info=0.3.1">0.3.1</a> <span class="tag">Untested</span> (140.76 MB)</li>
        </ul>
        "#;

        let manifest = parse_manifest_html(html, 1_700_000_000).unwrap();
        assert_eq!(manifest.fetched_at, 1_700_000_000);
        assert_eq!(manifest.recommended_version.as_deref(), Some("0.2.11"));
        assert_eq!(manifest.latest_version.as_deref(), Some("0.3.1"));
        let versions: Vec<&str> = manifest.releases.iter().map(|r| r.version.as_str()).collect();
        assert_eq!(versions, vec!["0.3.1", "0.3.0", "0.2.11", "0.1.79"]);

        assert!(manifest.releases[0].is_latest);
        assert_eq!(manifest.releases[0].tag, ReleaseTag::Untested);
        assert_eq!(manifest.releases[1].tag, ReleaseTag::Buggy);
        assert!(manifest.releases[1].tag.is_caution());
        assert!(manifest.releases[2].is_recommended);
        assert_eq!(manifest.releases[2].size_text, "119.12 MB");
        assert!(manifest.releases[2].size_bytes.unwrap() > 119_000_000);
    }

    #[test]
    fn parse_release_info_html_extracts_build_size_and_changelog() {
        let html = r#"
        <ul>
          <li>Version ID: 3465</li>
          <li>Size: 119.12 MB</li>
        </ul>
        <div class="changelog">
          <p>Graphics &amp; fixes</p>
          <ul>
            <li>Fixed &quot;Trees Planter&quot; crash<ul><li>Sub-fix for shadows</li></ul></li>
            <li>Restored NVIDIA overlay</li>
          </ul>
        </div>
        "#;

        let info = parse_release_info_html("0.2.11", html);
        assert_eq!(info.version, "0.2.11");
        assert_eq!(info.build, Some(3465));
        assert_eq!(info.size_text.as_deref(), Some("119.12 MB"));
        assert_eq!(
            info.changelog,
            vec![
                "Graphics & fixes",
                "• Fixed \"Trees Planter\" crash",
                "• Sub-fix for shadows",
                "• Restored NVIDIA overlay",
            ]
        );
    }

    #[test]
    fn verify_csp_zip_checks_required_core_files() {
        let dir = tempfile::tempdir().unwrap();

        let valid = make_zip(
            dir.path(),
            "ok.zip",
            &[
                ("dwrite.dll", b"MZ-fake"),
                ("extension/config/data_manifest.ini", b"[VERSION]\nSHADERS_PATCH=0.2.11\n"),
            ],
        );
        assert!(verify_csp_zip(&valid).is_ok());

        let nested = make_zip(
            dir.path(),
            "nested.zip",
            &[
                ("lights-patch/dwrite.dll", b"MZ-fake"),
                ("lights-patch/extension/config/data_manifest.ini", b"[VERSION]\n"),
            ],
        );
        assert!(verify_csp_zip(&nested).is_ok());

        let missing_manifest = make_zip(dir.path(), "no-manifest.zip", &[("dwrite.dll", b"MZ")]);
        assert!(verify_csp_zip(&missing_manifest).is_err());

        let garbage = dir.path().join("bad.zip");
        fs::write(&garbage, b"<html>not a zip</html>").unwrap();
        assert!(verify_csp_zip(&garbage).is_err());
    }
}
