//! Proton prefix and Custom Shaders Patch health checks and safe local installers.
//!
//! Checks are read-only. Font installation only copies already-owned TTFs from
//! `<ac_root>/content/fonts` into the prefix, and CSP installation extracts a
//! user-selected `.zip` or `.7z` archive into `<ac_root>`.

use std::collections::{BTreeSet, HashSet};
use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::{csp, csp_releases, launch, paths};

/// Official CSP downloads page (for manual download; cm-rs does not redistribute CSP binaries).
pub const CSP_PATCH_URL: &str = csp_releases::CSP_PATCH_URL;

/// Maximum rollback snapshots retained per AC installation.
const MAX_CSP_BACKUPS: usize = 3;

/// Required Verdana font files that CSP expects under `C:\windows\Fonts`.
const VERDANA_FONTS: &[&str] = &[
    "verdana.ttf",
    "verdanab.ttf",
    "verdanai.ttf",
    "verdanaz.ttf",
];

/// Segoe UI and Consolas fonts commonly bundled inside `<ac_root>/content/fonts`
/// that CSP references under `C:\windows\Fonts`.
const AC_BUNDLED_FONT_PREFIXES: &[&str] = &["segoe", "consola"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckStatus {
    Ok,
    Warn,
    Fail,
}

#[derive(Debug, Clone)]
pub struct Check {
    pub id: &'static str,
    pub label: &'static str,
    pub status: CheckStatus,
    pub detail: String,
    pub fix_hint: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DoctorReport {
    pub checks: Vec<Check>,
    pub compat_dir: Option<PathBuf>,
    pub csp_version: Option<String>,
    pub csp_build: Option<u32>,
    /// Missing font filenames that exist in `<ac_root>/content/fonts` and can be copied.
    pub missing_ac_fonts: Vec<String>,
    /// Missing Verdana filenames.
    pub missing_verdana: Vec<String>,
}

impl DoctorReport {
    pub fn counts(&self) -> (usize, usize, usize) {
        let mut ok = 0;
        let mut warn = 0;
        let mut fail = 0;
        for c in &self.checks {
            match c.status {
                CheckStatus::Ok => ok += 1,
                CheckStatus::Warn => warn += 1,
                CheckStatus::Fail => fail += 1,
            }
        }
        (ok, warn, fail)
    }

    pub fn summary(&self) -> String {
        let (_, warn, fail) = self.counts();
        if fail == 0 && warn == 0 {
            "All checks passed".into()
        } else if fail == 0 {
            format!("{warn} warning{}", if warn == 1 { "" } else { "s" })
        } else if warn == 0 {
            format!("{fail} issue{}", if fail == 1 { "" } else { "s" })
        } else {
            format!(
                "{fail} issue{}, {warn} warning{}",
                if fail == 1 { "" } else { "s" },
                if warn == 1 { "" } else { "s" }
            )
        }
    }
}

/// Runs all Proton prefix and CSP health checks for `ac_root`.
pub fn run(ac_root: &Path) -> DoctorReport {
    let mut checks = Vec::new();
    let compat_dir = if cfg!(windows) {
        None
    } else {
        paths::compat_data_dir(ac_root)
    };
    let dwrite_path = ac_root.join("dwrite.dll");
    let has_dwrite = dwrite_path.is_file();
    let csp_version = csp::installed_version(ac_root);
    let csp_build = csp::installed_build(ac_root);
    let mut missing_ac_fonts = Vec::new();
    let mut missing_verdana = Vec::new();

    #[cfg(not(windows))]
    {
        checks.push(check_steam_running());

        if let Some(compat) = &compat_dir {
            let pfx_win = compat.join("pfx/drive_c/windows");
            checks.push(if pfx_win.is_dir() {
                Check {
                    id: "prefix",
                    label: "Proton prefix",
                    status: CheckStatus::Ok,
                    detail: compat.display().to_string(),
                    fix_hint: None,
                }
            } else {
                Check {
                    id: "prefix",
                    label: "Proton prefix",
                    status: CheckStatus::Fail,
                    detail: format!("incomplete prefix at {}", compat.display()),
                    fix_hint: Some("Launch Assetto Corsa once from Steam to initialize the prefix.".into()),
                }
            });
        } else {
            checks.push(Check {
                id: "prefix",
                label: "Proton prefix",
                status: CheckStatus::Fail,
                detail: "not found".into(),
                fix_hint: Some("Set Assetto Corsa to use Proton in Steam and launch it once.".into()),
            });
        }

        checks.push(match launch::find_proton(ac_root) {
            Some(p) => Check {
                id: "proton",
                label: "Proton build",
                status: CheckStatus::Ok,
                detail: p
                    .parent()
                    .and_then(|d| d.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| p.display().to_string()),
                fix_hint: None,
            },
            None => Check {
                id: "proton",
                label: "Proton build",
                status: CheckStatus::Fail,
                detail: "no Proton script found".into(),
                fix_hint: Some("Install Proton in Steam or set a custom proton path in Settings.".into()),
            },
        });

        if Path::new("/etc/NIXOS").exists() {
            checks.push(match launch::find_steam_run() {
                Some(p) => Check {
                    id: "steam-run",
                    label: "steam-run wrapper",
                    status: CheckStatus::Ok,
                    detail: p.display().to_string(),
                    fix_hint: None,
                },
                None => Check {
                    id: "steam-run",
                    label: "steam-run wrapper",
                    status: CheckStatus::Fail,
                    detail: "missing from PATH (required on NixOS)".into(),
                    fix_hint: Some("Enable Steam / steam-run in your NixOS configuration.".into()),
                },
            });
        }

        let sdl_dirs = paths::steam_sdl_lib_dirs();
        checks.push(if !sdl_dirs.is_empty() {
            Check {
                id: "sdl2",
                label: "SDL2 gamepad libs",
                status: CheckStatus::Ok,
                detail: format!("{} arch dir(s) staged", sdl_dirs.len()),
                fix_hint: None,
            }
        } else {
            Check {
                id: "sdl2",
                label: "SDL2 gamepad libs",
                status: CheckStatus::Warn,
                detail: "libSDL2-2.0.so.0 not found".into(),
                fix_hint: Some("Install Steam Linux Runtime (Scout) so Proton XInput pads work.".into()),
            }
        });

        if let Some(compat) = &compat_dir {
            let fonts_dir = compat.join("pfx/drive_c/windows/Fonts");
            let installed = list_filenames_lower(&fonts_dir);

            missing_ac_fonts = find_missing_ac_fonts(ac_root, &installed);
            checks.push(if missing_ac_fonts.is_empty() {
                Check {
                    id: "fonts-segoe",
                    label: "Segoe UI / Consolas fonts",
                    status: CheckStatus::Ok,
                    detail: "installed in prefix".into(),
                    fix_hint: None,
                }
            } else {
                Check {
                    id: "fonts-segoe",
                    label: "Segoe UI / Consolas fonts",
                    status: CheckStatus::Warn,
                    detail: format!("{} missing ({})", missing_ac_fonts.len(), preview_names(&missing_ac_fonts)),
                    fix_hint: Some("Click \"Install AC fonts\" to copy them from content/fonts.".into()),
                }
            });

            missing_verdana = VERDANA_FONTS
                .iter()
                .filter(|f| !installed.contains(**f))
                .map(|f| (*f).to_string())
                .collect();
            checks.push(if missing_verdana.is_empty() {
                Check {
                    id: "fonts-verdana",
                    label: "Verdana fonts",
                    status: CheckStatus::Ok,
                    detail: "all 4 variants present".into(),
                    fix_hint: None,
                }
            } else {
                Check {
                    id: "fonts-verdana",
                    label: "Verdana fonts",
                    status: CheckStatus::Warn,
                    detail: format!("missing: {}", missing_verdana.join(", ")),
                    fix_hint: Some("Install Verdana into the prefix (e.g. via winetricks corefonts) for CSP UI text.".into()),
                }
            });
        }
    }

    checks.push(check_dwrite(has_dwrite, csp_version.as_deref(), csp_build));

    #[cfg(not(windows))]
    checks.push(check_dbghelp(compat_dir.as_deref(), has_dwrite));

    DoctorReport {
        checks,
        compat_dir,
        csp_version,
        csp_build,
        missing_ac_fonts,
        missing_verdana,
    }
}

fn check_dwrite(has_dwrite: bool, version: Option<&str>, build: Option<u32>) -> Check {
    match (has_dwrite, version, build) {
        (true, Some(v), Some(b)) => Check {
            id: "dwrite",
            label: "CSP / dwrite.dll",
            status: CheckStatus::Ok,
            detail: format!("CSP {v} (b{b}), dwrite.dll present"),
            fix_hint: None,
        },
        (true, Some(v), None) => Check {
            id: "dwrite",
            label: "CSP / dwrite.dll",
            status: CheckStatus::Ok,
            detail: format!("CSP {v}, dwrite.dll present"),
            fix_hint: None,
        },
        (true, None, _) => Check {
            id: "dwrite",
            label: "CSP / dwrite.dll",
            status: CheckStatus::Warn,
            detail: "dwrite.dll present, extension/config/data_manifest.ini missing".into(),
            fix_hint: Some("Reinstall a full CSP archive so extension/ matches dwrite.dll.".into()),
        },
        (false, Some(v), _) => Check {
            id: "dwrite",
            label: "CSP / dwrite.dll",
            status: CheckStatus::Fail,
            detail: format!("CSP {v} manifest found, but dwrite.dll is missing"),
            fix_hint: Some("Install a CSP archive so dwrite.dll sits next to acs.exe.".into()),
        },
        (false, None, _) => Check {
            id: "dwrite",
            label: "CSP / dwrite.dll",
            status: CheckStatus::Warn,
            detail: "CSP not installed".into(),
            fix_hint: Some(
                "Optional: fetch CSP versions below to install online, or install from a local archive."
                    .into(),
            ),
        },
    }
}

#[cfg(not(windows))]
fn check_dbghelp(compat_dir: Option<&Path>, has_dwrite: bool) -> Check {
    let Some(compat) = compat_dir else {
        return Check {
            id: "dbghelp",
            label: "dbghelp.dll proxy",
            status: if has_dwrite {
                CheckStatus::Warn
            } else {
                CheckStatus::Ok
            },
            detail: "cannot inspect (no prefix)".into(),
            fix_hint: None,
        };
    };

    let sys32 = compat.join("pfx/drive_c/windows/system32");
    if launch::has_prefix_dbghelp_proxy(compat) {
        return Check {
            id: "dbghelp",
            label: "dbghelp.dll proxy",
            status: CheckStatus::Ok,
            detail: "proxy, dbghelp_wine.dll, and acs.publics.tsv present".into(),
            fix_hint: None,
        };
    }

    let proxy = sys32.join("dbghelp.dll");
    let proxy_is_file = fs::symlink_metadata(&proxy).is_ok_and(|m| m.file_type().is_file());
    let has_backend = sys32.join("dbghelp_wine.dll").is_file();
    let has_syms = sys32.join("acs.publics.tsv").is_file();

    if !has_dwrite {
        return Check {
            id: "dbghelp",
            label: "dbghelp.dll proxy",
            status: CheckStatus::Ok,
            detail: "not needed without CSP".into(),
            fix_hint: None,
        };
    }

    let mut missing = Vec::new();
    if !proxy_is_file {
        missing.push("dbghelp.dll proxy");
    }
    if !has_backend {
        missing.push("dbghelp_wine.dll");
    }
    if !has_syms {
        missing.push("acs.publics.tsv");
    }
    Check {
        id: "dbghelp",
        label: "dbghelp.dll proxy",
        status: CheckStatus::Warn,
        detail: format!("incomplete/missing ({})", missing.join(", ")),
        fix_hint: Some("CSP on Proton often needs a local dbghelp.dll proxy matching your Proton build plus acs.publics.tsv.".into()),
    }
}

#[cfg(not(windows))]
fn check_steam_running() -> Check {
    if let Some(pid) = find_steam_pid() {
        Check {
            id: "steam",
            label: "Steam client",
            status: CheckStatus::Ok,
            detail: format!("running (pid {pid})"),
            fix_hint: None,
        }
    } else {
        Check {
            id: "steam",
            label: "Steam client",
            status: CheckStatus::Warn,
            detail: "not running".into(),
            fix_hint: Some("Start Steam before launching Assetto Corsa so the Steam API initializes.".into()),
        }
    }
}

#[cfg(not(windows))]
fn find_steam_pid() -> Option<u32> {
    if let Some(home) = dirs::home_dir() {
        for rel in [".steam/steam.pid", ".var/app/com.valvesoftware.Steam/.steam/steam.pid"] {
            if let Ok(text) = fs::read_to_string(home.join(rel))
                && let Ok(pid) = text.trim().parse::<u32>()
                && is_live_steam_pid(pid)
            {
                return Some(pid);
            }
        }
    }
    let entries = fs::read_dir("/proc").ok()?;
    for entry in entries.flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        if is_live_steam_pid(pid) {
            return Some(pid);
        }
    }
    None
}

#[cfg(not(windows))]
fn is_live_steam_pid(pid: u32) -> bool {
    let comm_path = format!("/proc/{pid}/comm");
    let Ok(comm) = fs::read_to_string(&comm_path) else {
        return false;
    };
    if comm.trim() != "steam" {
        return false;
    }
    let stat_path = format!("/proc/{pid}/stat");
    if let Ok(stat) = fs::read_to_string(&stat_path)
        && let Some((_, rest)) = stat.rsplit_once(')')
        && rest.trim_start().starts_with('Z')
    {
        return false;
    }
    true
}

fn list_filenames_lower(dir: &Path) -> HashSet<String> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_file())
        .map(|e| e.file_name().to_string_lossy().to_lowercase())
        .collect()
}

fn is_ac_csp_font(lower_name: &str) -> bool {
    (lower_name.ends_with(".ttf") || lower_name.ends_with(".otf"))
        && AC_BUNDLED_FONT_PREFIXES
            .iter()
            .any(|prefix| lower_name.starts_with(prefix))
}

fn find_missing_ac_fonts(ac_root: &Path, installed_lower: &HashSet<String>) -> Vec<String> {
    let src = ac_root.join("content/fonts");
    let mut missing: Vec<String> = fs::read_dir(src)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_file())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let lower = name.to_lowercase();
            (is_ac_csp_font(&lower) && !installed_lower.contains(&lower)).then_some(name)
        })
        .collect();
    missing.sort();
    missing
}

fn preview_names(names: &[String]) -> String {
    if names.len() <= 3 {
        names.join(", ")
    } else {
        format!("{}, +{} more", names[..3].join(", "), names.len() - 3)
    }
}

/// Copies missing Segoe UI / Consolas fonts from `<ac_root>/content/fonts` into
/// the Proton prefix's `C:\windows\Fonts`. Existing files are never overwritten.
pub fn install_bundled_fonts(ac_root: &Path) -> Result<usize> {
    if cfg!(windows) {
        return Ok(0);
    }
    let compat = paths::compat_data_dir(ac_root)
        .context("Proton prefix not found; launch Assetto Corsa from Steam once first")?;
    let dst_dir = compat.join("pfx/drive_c/windows/Fonts");
    fs::create_dir_all(&dst_dir)
        .with_context(|| format!("creating {}", dst_dir.display()))?;
    let installed = list_filenames_lower(&dst_dir);
    let missing = find_missing_ac_fonts(ac_root, &installed);
    let src_dir = ac_root.join("content/fonts");
    let mut copied = 0usize;
    for name in missing {
        let src = src_dir.join(&name);
        let dst = dst_dir.join(&name);
        if src.is_file() && !dst.exists() {
            fs::copy(&src, &dst)
                .with_context(|| format!("copying {} to {}", src.display(), dst.display()))?;
            copied += 1;
        }
    }
    Ok(copied)
}

/// Metadata describing one CSP rollback snapshot stored on disk.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CspBackup {
    pub id: String,
    pub created_at: u64,
    pub ac_root: PathBuf,
    pub previous_version: Option<String>,
    pub previous_build: Option<u32>,
    pub previous_had_dwrite: bool,
    pub installed_version: Option<String>,
    pub installed_build: Option<u32>,
    pub source: String,
    pub backed_up_files: Vec<String>,
    pub added_files: Vec<String>,
    pub previous_managed_files: Option<Vec<String>>,
    pub size_bytes: u64,
}

impl CspBackup {
    /// Human-readable label of what this snapshot restores to.
    pub fn restore_label(&self) -> String {
        match (&self.previous_version, self.previous_build, self.previous_had_dwrite) {
            (Some(v), Some(b), _) => format!("CSP {v} (b{b})"),
            (Some(v), None, _) => format!("CSP {v}"),
            (None, _, true) => "Previous CSP (unversioned dwrite.dll)".into(),
            (None, _, false) => "No CSP (clean uninstall)".into(),
        }
    }
}

/// Summary returned after installing CSP (online or from a local archive).
#[derive(Debug, Clone)]
pub struct CspInstallOutcome {
    pub files_copied: usize,
    pub files_removed: usize,
    pub installed_version: Option<String>,
    pub installed_build: Option<u32>,
    pub backup_id: String,
    pub from_cache: bool,
}

/// Summary returned after rolling back CSP to a previous snapshot.
#[derive(Debug, Clone)]
pub struct CspRollbackOutcome {
    pub restored_version: Option<String>,
    pub restored_build: Option<u32>,
    pub files_restored: usize,
    pub files_removed: usize,
    pub snapshots_applied: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CspInstallState {
    ac_root: PathBuf,
    version: Option<String>,
    build: Option<u32>,
    managed_files: Vec<String>,
}

fn csp_backups_dir() -> Result<PathBuf> {
    let base = dirs::data_local_dir()
        .or_else(dirs::cache_dir)
        .context("cannot resolve local data directory for CSP backups")?;
    Ok(base.join("cm-rs").join("csp-backups"))
}

fn canonical_root(ac_root: &Path) -> PathBuf {
    fs::canonicalize(ac_root).unwrap_or_else(|_| ac_root.to_path_buf())
}

fn root_hash_hex(ac_root: &Path) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in ac_root.to_string_lossy().as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn install_state_path(backups_dir: &Path, canon_root: &Path) -> PathBuf {
    backups_dir.join(format!("state-{}.json", root_hash_hex(canon_root)))
}

fn load_install_state(backups_dir: &Path, canon_root: &Path) -> Option<CspInstallState> {
    let text = fs::read_to_string(install_state_path(backups_dir, canon_root)).ok()?;
    let state: CspInstallState = serde_json::from_str(&text).ok()?;
    (canonical_root(&state.ac_root) == canon_root).then_some(state)
}

fn save_install_state(backups_dir: &Path, canon_root: &Path, state: Option<&CspInstallState>) -> Result<()> {
    let path = install_state_path(backups_dir, canon_root);
    match state {
        Some(s) => {
            fs::create_dir_all(backups_dir)?;
            let json = serde_json::to_string_pretty(s)?;
            let tmp = path.with_extension("json.tmp");
            fs::write(&tmp, json)?;
            fs::rename(&tmp, &path)?;
        }
        None => {
            let _ = fs::remove_file(&path);
        }
    }
    Ok(())
}

/// Lists all available CSP rollback snapshots for `ac_root`, newest first.
pub fn list_csp_backups(ac_root: &Path) -> Vec<CspBackup> {
    let Ok(dir) = csp_backups_dir() else {
        return Vec::new();
    };
    list_csp_backups_in(&dir, ac_root)
}

fn list_csp_backups_in(backups_dir: &Path, ac_root: &Path) -> Vec<CspBackup> {
    let Ok(entries) = fs::read_dir(backups_dir) else {
        return Vec::new();
    };
    let canon = canonical_root(ac_root);
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".tmp") {
            continue;
        }
        let Ok(text) = fs::read_to_string(path.join("meta.json")) else {
            continue;
        };
        let Ok(meta) = serde_json::from_str::<CspBackup>(&text) else {
            continue;
        };
        if canonical_root(&meta.ac_root) == canon {
            out.push(meta);
        }
    }
    out.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| b.id.cmp(&a.id)));
    out
}

/// Removes all stored CSP rollback snapshots for `ac_root` and returns `(count, bytes_freed)`.
pub fn clear_csp_backups(ac_root: &Path) -> Result<(usize, u64)> {
    let dir = csp_backups_dir()?;
    clear_csp_backups_in(&dir, ac_root)
}

fn clear_csp_backups_in(backups_dir: &Path, ac_root: &Path) -> Result<(usize, u64)> {
    let backups = list_csp_backups_in(backups_dir, ac_root);
    let mut count = 0usize;
    let mut freed = 0u64;
    for b in backups {
        let snap_dir = backups_dir.join(&b.id);
        if snap_dir.is_dir() {
            fs::remove_dir_all(&snap_dir)
                .with_context(|| format!("removing backup {}", snap_dir.display()))?;
            count += 1;
            freed = freed.saturating_add(b.size_bytes);
        }
    }
    Ok((count, freed))
}

/// Safely extracts a user-selected CSP archive (`.zip` or `.7z`) into `ac_root`,
/// automatically creating a rollback snapshot first.
pub fn install_csp_archive(archive: &Path, ac_root: &Path) -> Result<usize> {
    let source = archive
        .file_name()
        .map(|n| format!("archive:{}", n.to_string_lossy()))
        .unwrap_or_else(|| "archive".into());
    let outcome = install_csp_archive_with_backup(archive, ac_root, &source)?;
    Ok(outcome.files_copied)
}

/// Downloads (or reuses cached) official CSP release `version` and installs it into
/// `ac_root` with an automatic rollback snapshot.
pub fn install_csp_online<F>(
    version: &str,
    expected_size: Option<u64>,
    ac_root: &Path,
    on_progress: F,
) -> Result<CspInstallOutcome>
where
    F: FnMut(csp_releases::DownloadProgress),
{
    if !ac_root.is_dir() {
        bail!("Assetto Corsa folder not found: {}", ac_root.display());
    }
    let (archive, from_cache) =
        csp_releases::download_release(version, expected_size, on_progress)?;
    let mut outcome =
        install_csp_archive_with_backup(&archive, ac_root, &format!("online:{version}"))?;
    outcome.from_cache = from_cache;
    Ok(outcome)
}

/// Extracts a CSP archive (`.zip` or `.7z`), snapshots overwritten/managed files for
/// clean rollback, installs the new payload, and removes obsolete CSP-managed files.
pub fn install_csp_archive_with_backup(
    archive: &Path,
    ac_root: &Path,
    source: &str,
) -> Result<CspInstallOutcome> {
    let backups_dir = csp_backups_dir()?;
    install_csp_archive_with_backup_in(archive, ac_root, source, &backups_dir)
}

fn install_csp_archive_with_backup_in(
    archive: &Path,
    ac_root: &Path,
    source: &str,
    backups_dir: &Path,
) -> Result<CspInstallOutcome> {
    if !ac_root.is_dir() {
        bail!("Assetto Corsa folder not found: {}", ac_root.display());
    }
    let ext = archive
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    let tmp = tempfile::tempdir().context("creating temporary extraction directory")?;
    match ext.as_str() {
        "zip" => extract_zip(archive, tmp.path())?,
        "7z" => extract_7z(archive, tmp.path())?,
        other => bail!("unsupported CSP archive format '.{other}' (expected .zip or .7z)"),
    }

    let payload_root = find_csp_payload_root(tmp.path())
        .context("archive does not look like a CSP release (expected dwrite.dll and extension/)")?;
    let incoming_version = csp::installed_version(&payload_root);
    let incoming_build = csp::installed_build(&payload_root);

    let mut new_files = Vec::new();
    collect_rel_files(&payload_root, &payload_root, &mut new_files)?;
    new_files.sort();
    let new_set: HashSet<&str> = new_files.iter().map(String::as_str).collect();

    let canon = canonical_root(ac_root);
    fs::create_dir_all(backups_dir)
        .with_context(|| format!("creating {}", backups_dir.display()))?;

    let prev_version = csp::installed_version(&canon);
    let prev_build = csp::installed_build(&canon);
    let prev_had_dwrite = canon.join("dwrite.dll").is_file();
    let prev_state = load_install_state(backups_dir, &canon);
    let prev_managed_files = prev_state.as_ref().map(|s| s.managed_files.clone());

    let mut to_backup_set = BTreeSet::new();
    let mut added_files = Vec::new();
    for rel in &new_files {
        let dst = canon.join(rel);
        if dst.is_file() {
            to_backup_set.insert(rel.clone());
        } else {
            added_files.push(rel.clone());
        }
    }

    let mut obsolete_files = Vec::new();
    if let Some(prev_files) = &prev_managed_files {
        for rel in prev_files {
            if sanitize_rel_path(rel).ok().flatten().is_none() {
                continue;
            }
            let existing = canon.join(rel);
            if existing.is_file() {
                to_backup_set.insert(rel.clone());
                if !new_set.contains(rel.as_str()) {
                    obsolete_files.push(rel.clone());
                }
            }
        }
    }

    let backed_up_files: Vec<String> = to_backup_set.into_iter().collect();
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let now_secs = (now_ms / 1000) as u64;
    let prev_tag = prev_version
        .as_deref()
        .unwrap_or(if prev_had_dwrite { "custom" } else { "none" })
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' })
        .collect::<String>();
    let backup_id = format!("{now_ms:016}-{prev_tag}");

    let staging_dir = backups_dir.join(format!("{backup_id}.tmp"));
    let final_dir = backups_dir.join(&backup_id);
    if staging_dir.exists() {
        let _ = fs::remove_dir_all(&staging_dir);
    }
    let stage_res = (|| -> Result<CspBackup> {
        let files_root = staging_dir.join("files");
        fs::create_dir_all(&files_root)?;
        let mut size_bytes = 0u64;
        for rel in &backed_up_files {
            let src = canon.join(rel);
            let dst = files_root.join(rel);
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)?;
            }
            let copied = fs::copy(&src, &dst)
                .with_context(|| format!("backing up {} before CSP install", src.display()))?;
            size_bytes = size_bytes.saturating_add(copied);
        }
        let meta = CspBackup {
            id: backup_id.clone(),
            created_at: now_secs,
            ac_root: canon.clone(),
            previous_version: prev_version.clone(),
            previous_build: prev_build,
            previous_had_dwrite: prev_had_dwrite,
            installed_version: incoming_version.clone(),
            installed_build: incoming_build,
            source: source.to_owned(),
            backed_up_files: backed_up_files.clone(),
            added_files: added_files.clone(),
            previous_managed_files: prev_managed_files.clone(),
            size_bytes,
        };
        let meta_json = serde_json::to_string_pretty(&meta)?;
        fs::write(staging_dir.join("meta.json"), meta_json)?;
        fs::rename(&staging_dir, &final_dir)?;
        Ok(meta)
    })();

    let backup_meta = match stage_res {
        Ok(m) => m,
        Err(e) => {
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(e);
        }
    };

    let apply_res = (|| -> Result<(usize, usize)> {
        let files_copied = copy_tree(&payload_root, &canon)?;
        let mut files_removed = 0usize;
        for rel in &obsolete_files {
            let path = canon.join(rel);
            if path.is_file() {
                fs::remove_file(&path)
                    .with_context(|| format!("removing obsolete CSP file {}", path.display()))?;
                prune_empty_parents(path.parent(), &canon);
                files_removed += 1;
            }
        }
        Ok((files_copied, files_removed))
    })();

    let (files_copied, files_removed) = match apply_res {
        Ok(counts) => counts,
        Err(e) => {
            // Best-effort automatic recovery from the snapshot we just created.
            let _ = apply_single_snapshot(&canon, &final_dir, &backup_meta);
            let _ = fs::remove_dir_all(&final_dir);
            return Err(e);
        }
    };

    let new_state = CspInstallState {
        ac_root: canon.clone(),
        version: incoming_version.clone(),
        build: incoming_build,
        managed_files: new_files,
    };
    save_install_state(backups_dir, &canon, Some(&new_state))?;
    prune_old_backups(backups_dir, &canon, MAX_CSP_BACKUPS);

    Ok(CspInstallOutcome {
        files_copied,
        files_removed,
        installed_version: incoming_version,
        installed_build: incoming_build,
        backup_id,
        from_cache: false,
    })
}

/// Rolls `ac_root` back to the state captured by `snapshot_id`.
///
/// When rolling back past newer snapshots, each intermediate snapshot is applied in
/// reverse chronological order so every added file is removed and every overwritten
/// file returns to its exact prior bytes without touching user files.
pub fn rollback_csp(ac_root: &Path, snapshot_id: &str) -> Result<CspRollbackOutcome> {
    let backups_dir = csp_backups_dir()?;
    rollback_csp_in(ac_root, snapshot_id, &backups_dir)
}

fn rollback_csp_in(
    ac_root: &Path,
    snapshot_id: &str,
    backups_dir: &Path,
) -> Result<CspRollbackOutcome> {
    if !ac_root.is_dir() {
        bail!("Assetto Corsa folder not found: {}", ac_root.display());
    }
    let canon = canonical_root(ac_root);
    let backups = list_csp_backups_in(backups_dir, &canon);
    let Some(target_idx) = backups.iter().position(|b| b.id == snapshot_id) else {
        bail!("rollback snapshot {snapshot_id:?} not found");
    };
    let chain = &backups[..=target_idx];

    // Pre-validate every snapshot in the chain before mutating AC files.
    for snap in chain {
        let snap_dir = backups_dir.join(&snap.id);
        let files_root = snap_dir.join("files");
        for rel in &snap.backed_up_files {
            if sanitize_rel_path(rel)?.is_none() {
                bail!("invalid path in backup {}: {rel:?}", snap.id);
            }
            if !files_root.join(rel).is_file() {
                bail!("backup {} is missing stored file {rel}", snap.id);
            }
        }
        for rel in &snap.added_files {
            if sanitize_rel_path(rel)?.is_none() {
                bail!("invalid path in backup {}: {rel:?}", snap.id);
            }
        }
    }

    let mut total_restored = 0usize;
    let mut total_removed = 0usize;
    for snap in chain {
        let snap_dir = backups_dir.join(&snap.id);
        let (restored, removed) = apply_single_snapshot(&canon, &snap_dir, snap)?;
        total_restored += restored;
        total_removed += removed;
    }

    let target = &chain[chain.len() - 1];
    let restored_state = target.previous_managed_files.as_ref().map(|files| CspInstallState {
        ac_root: canon.clone(),
        version: target.previous_version.clone(),
        build: target.previous_build,
        managed_files: files.clone(),
    });
    save_install_state(backups_dir, &canon, restored_state.as_ref())?;

    for snap in chain {
        let _ = fs::remove_dir_all(backups_dir.join(&snap.id));
    }

    Ok(CspRollbackOutcome {
        restored_version: csp::installed_version(&canon),
        restored_build: csp::installed_build(&canon),
        files_restored: total_restored,
        files_removed: total_removed,
        snapshots_applied: chain.len(),
    })
}

fn apply_single_snapshot(
    canon_root: &Path,
    snap_dir: &Path,
    snap: &CspBackup,
) -> Result<(usize, usize)> {
    let files_root = snap_dir.join("files");
    let mut restored = 0usize;
    for rel in &snap.backed_up_files {
        let src = files_root.join(rel);
        let dst = canon_root.join(rel);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(&src, &dst)
            .with_context(|| format!("restoring {} to {}", src.display(), dst.display()))?;
        restored += 1;
    }

    let mut removed = 0usize;
    for rel in &snap.added_files {
        let target = canon_root.join(rel);
        if target.is_file() {
            fs::remove_file(&target)
                .with_context(|| format!("removing {} during rollback", target.display()))?;
            prune_empty_parents(target.parent(), canon_root);
            removed += 1;
        }
    }
    Ok((restored, removed))
}

fn prune_old_backups(backups_dir: &Path, canon_root: &Path, keep: usize) {
    let backups = list_csp_backups_in(backups_dir, canon_root);
    for old in backups.into_iter().skip(keep) {
        let _ = fs::remove_dir_all(backups_dir.join(&old.id));
    }
}

fn collect_rel_files(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<()> {
    for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_dir() {
            collect_rel_files(root, &path, out)?;
        } else if meta.file_type().is_file() {
            let rel = path
                .strip_prefix(root)
                .with_context(|| format!("stripping prefix {}", root.display()))?;
            let normalized = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            if !normalized.is_empty() {
                out.push(normalized);
            }
        }
    }
    Ok(())
}

fn prune_empty_parents(mut dir: Option<&Path>, stop_at: &Path) {
    while let Some(cur) = dir {
        if cur == stop_at || !cur.starts_with(stop_at) {
            break;
        }
        match fs::remove_dir(cur) {
            Ok(()) => dir = cur.parent(),
            Err(_) => break,
        }
    }
}

fn find_csp_payload_root(dir: &Path) -> Option<PathBuf> {
    let looks_like_csp = |p: &Path| {
        p.join("dwrite.dll").is_file() && p.join("extension").is_dir()
    };
    if looks_like_csp(dir) {
        return Some(dir.to_path_buf());
    }
    let mut entries = fs::read_dir(dir).ok()?.flatten().filter(|e| e.path().is_dir());
    let first = entries.next()?;
    if entries.next().is_some() {
        return None;
    }
    let path = first.path();
    looks_like_csp(&path).then_some(path)
}

fn sanitize_rel_path(name: &str) -> Result<Option<PathBuf>> {
    let normalized = name.replace('\\', "/");
    let mut out = PathBuf::new();
    for comp in Path::new(&normalized).components() {
        match comp {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                bail!("unsafe path in archive: {name:?}");
            }
        }
    }
    if out.as_os_str().is_empty() {
        Ok(None)
    } else {
        Ok(Some(out))
    }
}

fn extract_zip(archive: &Path, dst: &Path) -> Result<()> {
    let file = File::open(archive).with_context(|| format!("opening {}", archive.display()))?;
    let mut zip = zip::ZipArchive::new(file)
        .with_context(|| format!("reading zip {}", archive.display()))?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).context("reading zip entry")?;
        let Some(rel) = sanitize_rel_path(entry.name())? else {
            continue;
        };
        let target = dst.join(rel);
        if entry.is_dir() {
            fs::create_dir_all(&target)?;
        } else {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = File::create(&target)
                .with_context(|| format!("creating {}", target.display()))?;
            io::copy(&mut entry, &mut out)
                .with_context(|| format!("writing {}", target.display()))?;
        }
    }
    Ok(())
}

fn extract_7z(archive: &Path, dst: &Path) -> Result<()> {
    let mut reader = sevenz_rust2::ArchiveReader::open(archive, sevenz_rust2::Password::empty())
        .with_context(|| format!("opening 7z archive {}", archive.display()))?;
    let mut failure = None;
    let res = reader.for_each_entries_with_decision(|entry, data| {
        if entry.is_anti_item() {
            return Ok(sevenz_rust2::EntryDecision::Continue);
        }
        let step = (|| -> Result<()> {
            let Some(rel) = sanitize_rel_path(entry.name())? else {
                return Ok(());
            };
            let target = dst.join(rel);
            if entry.is_directory() {
                fs::create_dir_all(&target)?;
            } else {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                let mut out = File::create(&target)
                    .with_context(|| format!("creating {}", target.display()))?;
                io::copy(data, &mut out)
                    .with_context(|| format!("writing {}", target.display()))?;
            }
            Ok(())
        })();
        match step {
            Ok(()) => Ok(sevenz_rust2::EntryDecision::Continue),
            Err(e) => {
                failure = Some(e);
                Ok(sevenz_rust2::EntryDecision::Stop)
            }
        }
    });
    if let Some(e) = failure {
        return Err(e);
    }
    res.with_context(|| format!("extracting 7z archive {}", archive.display()))?;
    Ok(())
}

fn copy_tree(src: &Path, dst: &Path) -> Result<usize> {
    let mut copied = 0usize;
    for entry in fs::read_dir(src).with_context(|| format!("reading {}", src.display()))? {
        let entry = entry?;
        let from = entry.path();
        let name = entry.file_name();
        let to = dst.join(&name);
        let meta = fs::symlink_metadata(&from)?;
        if meta.file_type().is_dir() {
            fs::create_dir_all(&to)?;
            copied += copy_tree(&from, &to)?;
        } else if meta.file_type().is_file() {
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(&from, &to)
                .with_context(|| format!("copying {} to {}", from.display(), to.display()))?;
            copied += 1;
        }
    }
    Ok(copied)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use zip::write::SimpleFileOptions;

    fn make_csp_zip(
        dir: &Path,
        name: &str,
        version: &str,
        build: u32,
        extra: &[(&str, &[u8])],
    ) -> PathBuf {
        let path = dir.join(name);
        let file = File::create(&path).unwrap();
        let mut zw = zip::ZipWriter::new(file);
        let opts = SimpleFileOptions::default();

        let dwrite = format!("dwrite-bytes-{version}-{build}");
        zw.start_file("dwrite.dll", opts).unwrap();
        zw.write_all(dwrite.as_bytes()).unwrap();

        let manifest = format!(
            "[VERSION]\nSHADERS_PATCH={version}\nSHADERS_PATCH_BUILD={build}\n"
        );
        zw.start_file("extension/config/data_manifest.ini", opts)
            .unwrap();
        zw.write_all(manifest.as_bytes()).unwrap();

        for (rel, bytes) in extra {
            zw.start_file(*rel, opts).unwrap();
            zw.write_all(bytes).unwrap();
        }
        zw.finish().unwrap();
        path
    }

    #[test]
    fn install_upgrade_and_multi_step_rollback_preserves_user_files() {
        let tmp = tempfile::tempdir().unwrap();
        let ac_root = tmp.path().join("ac");
        let backups_dir = tmp.path().join("backups");
        fs::create_dir_all(&ac_root).unwrap();

        // Pre-existing user script inside extension/ must survive installs and rollbacks.
        let user_script = ac_root.join("extension/lua/joypad-assist/my_mod/assist.lua");
        fs::create_dir_all(user_script.parent().unwrap()).unwrap();
        fs::write(&user_script, b"-- keep me").unwrap();

        let zip_v1 = make_csp_zip(
            tmp.path(),
            "v1.zip",
            "0.1.75",
            1750,
            &[("extension/config/v1_only.ini", b"v1")],
        );
        let zip_v2 = make_csp_zip(
            tmp.path(),
            "v2.zip",
            "0.1.76",
            1760,
            &[("extension/config/v2_only.ini", b"v2")],
        );

        // 1. Clean install v1.
        let out1 =
            install_csp_archive_with_backup_in(&zip_v1, &ac_root, "online:0.1.75", &backups_dir)
                .unwrap();
        assert_eq!(out1.installed_version.as_deref(), Some("0.1.75"));
        assert_eq!(out1.installed_build, Some(1750));
        assert_eq!(out1.files_removed, 0);
        assert!(ac_root.join("extension/config/v1_only.ini").is_file());

        // Ensure distinct millisecond timestamp for second backup id.
        std::thread::sleep(std::time::Duration::from_millis(5));

        // 2. Upgrade to v2: obsolete v1_only.ini is removed, v2_only.ini added, user script untouched.
        let out2 =
            install_csp_archive_with_backup_in(&zip_v2, &ac_root, "online:0.1.76", &backups_dir)
                .unwrap();
        assert_eq!(out2.installed_version.as_deref(), Some("0.1.76"));
        assert_eq!(out2.files_removed, 1);
        assert!(!ac_root.join("extension/config/v1_only.ini").exists());
        assert!(ac_root.join("extension/config/v2_only.ini").is_file());
        assert_eq!(fs::read(&user_script).unwrap(), b"-- keep me");

        let backups = list_csp_backups_in(&backups_dir, &ac_root);
        assert_eq!(backups.len(), 2);
        assert_eq!(backups[0].restore_label(), "CSP 0.1.75 (b1750)");
        assert_eq!(backups[1].restore_label(), "No CSP (clean uninstall)");

        // 3. 1-step rollback back to v1.
        let rb1 = rollback_csp_in(&ac_root, &backups[0].id, &backups_dir).unwrap();
        assert_eq!(rb1.snapshots_applied, 1);
        assert_eq!(rb1.restored_version.as_deref(), Some("0.1.75"));
        assert_eq!(rb1.restored_build, Some(1750));
        assert!(ac_root.join("extension/config/v1_only.ini").is_file());
        assert!(!ac_root.join("extension/config/v2_only.ini").exists());
        assert_eq!(
            fs::read_to_string(ac_root.join("dwrite.dll")).unwrap(),
            "dwrite-bytes-0.1.75-1750"
        );
        assert_eq!(fs::read(&user_script).unwrap(), b"-- keep me");

        // 4. Re-upgrade to v2, then jump-rollback 2 steps straight to clean uninstall.
        std::thread::sleep(std::time::Duration::from_millis(5));
        install_csp_archive_with_backup_in(&zip_v2, &ac_root, "online:0.1.76", &backups_dir)
            .unwrap();
        let backups2 = list_csp_backups_in(&backups_dir, &ac_root);
        assert_eq!(backups2.len(), 2);
        let rb2 = rollback_csp_in(&ac_root, &backups2[1].id, &backups_dir).unwrap();
        assert_eq!(rb2.snapshots_applied, 2);
        assert_eq!(rb2.restored_version, None);
        assert!(!ac_root.join("dwrite.dll").exists());
        assert!(!ac_root.join("extension/config/v1_only.ini").exists());
        assert!(!ac_root.join("extension/config/v2_only.ini").exists());
        assert_eq!(fs::read(&user_script).unwrap(), b"-- keep me");
        assert!(list_csp_backups_in(&backups_dir, &ac_root).is_empty());
    }

    #[test]
    fn backup_pruning_caps_at_max_and_clear_removes_all() {
        let tmp = tempfile::tempdir().unwrap();
        let ac_root = tmp.path().join("ac");
        let backups_dir = tmp.path().join("backups");
        fs::create_dir_all(&ac_root).unwrap();

        for idx in 1..=5u32 {
            let zip = make_csp_zip(
                tmp.path(),
                &format!("v{idx}.zip"),
                &format!("0.2.{idx}"),
                2000 + idx,
                &[],
            );
            install_csp_archive_with_backup_in(&zip, &ac_root, "test", &backups_dir).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        let backups = list_csp_backups_in(&backups_dir, &ac_root);
        assert_eq!(backups.len(), MAX_CSP_BACKUPS);
        assert_eq!(backups[0].previous_version.as_deref(), Some("0.2.4"));

        let (removed, freed) = clear_csp_backups_in(&backups_dir, &ac_root).unwrap();
        assert_eq!(removed, MAX_CSP_BACKUPS);
        assert!(freed > 0);
        assert!(list_csp_backups_in(&backups_dir, &ac_root).is_empty());
    }

    #[test]
    fn archive_with_path_traversal_is_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let ac_root = tmp.path().join("ac");
        let backups_dir = tmp.path().join("backups");
        fs::create_dir_all(&ac_root).unwrap();

        let bad_zip = make_csp_zip(
            tmp.path(),
            "evil.zip",
            "0.2.11",
            3465,
            &[("../escaped.txt", b"nope")],
        );
        let err = install_csp_archive_with_backup_in(&bad_zip, &ac_root, "test", &backups_dir)
            .unwrap_err();
        assert!(err.to_string().contains("unsafe path"));
        assert!(!tmp.path().join("escaped.txt").exists());
    }
}
