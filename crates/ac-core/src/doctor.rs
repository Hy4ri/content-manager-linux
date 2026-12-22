//! Proton prefix and Custom Shaders Patch health checks and safe local installers.
//!
//! Checks are read-only. Font installation only copies already-owned TTFs from
//! `<ac_root>/content/fonts` into the prefix, and CSP installation extracts a
//! user-selected `.zip` or `.7z` archive into `<ac_root>`.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::{csp, launch, paths};

/// Official CSP downloads page (for manual download; cm-rs does not redistribute CSP binaries).
pub const CSP_PATCH_URL: &str = "https://acstuff.club/patch/";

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
            fix_hint: Some("Optional: click \"Install / update CSP…\" to install a downloaded CSP archive.".into()),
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

/// Safely extracts a user-selected CSP archive (`.zip` or `.7z`) into `ac_root`.
/// Handles archives with `dwrite.dll`/`extension/` at the root or inside a single
/// top-level folder, and rejects path traversal entries.
pub fn install_csp_archive(archive: &Path, ac_root: &Path) -> Result<usize> {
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
    let count = copy_tree(&payload_root, ac_root)?;
    Ok(count)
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
