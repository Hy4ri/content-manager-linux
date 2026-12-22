//! Saved replay discovery, launch preparation, and safe deletion.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::{Context, Result, bail};

use crate::paths;

#[derive(Debug, Clone)]
pub struct ReplayEntry {
    pub file_name: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub modified: u64,
    /// `""` for top-level `replay/`, `"temp"` for `replay/temp/`.
    pub category: String,
    /// Session kind parsed from Kunos temp filenames (`AC_DDMMYY-HHMMSS_<CODE>_...`).
    pub session_kind: Option<String>,
}

/// Parse session type code from AC's auto-generated replay names like
/// `AC_221226-171500_R_ks_mazda_mx5_cup_imola.acreplay`.
pub fn parse_ac_session_kind(file_name: &str) -> Option<String> {
    let rest = file_name.strip_prefix("AC_")?;
    let mut parts = rest.splitn(3, '_');
    let _stamp = parts.next()?;
    let code = parts.next()?;
    let label = match code.to_ascii_uppercase().as_str() {
        "P" => "Practice",
        "Q" => "Qualifying",
        "R" => "Race",
        "H" => "Hotlap",
        "T" => "Time Attack",
        "D" => "Drift",
        "O" => "Online",
        _ => return None,
    };
    Some(label.to_owned())
}

impl ReplayEntry {
    /// Relative replay path formatted for AC's `[REPLAY] FILENAME` key.
    pub fn ini_filename(&self) -> String {
        if self.category.is_empty() {
            self.file_name.clone()
        } else {
            format!("{}\\{}", self.category, self.file_name)
        }
    }
}

pub fn replays_dir(ac_root: &Path) -> Option<PathBuf> {
    Some(paths::documents_ac_dir(ac_root)?.join("replay"))
}

fn scan_dir(dir: &Path, category: &str, out: &mut Vec<ReplayEntry>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".ini") || lower.ends_with(".json") || lower.ends_with(".txt") {
            continue;
        }
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let session_kind = parse_ac_session_kind(name);
        let file_name = name.to_owned();
        out.push(ReplayEntry {
            file_name,
            path,
            size_bytes: meta.len(),
            modified,
            category: category.to_owned(),
            session_kind,
        });
    }
}

/// Lists saved replays from `Documents/Assetto Corsa/replay` and `replay/temp`, newest first.
pub fn list_replays(ac_root: &Path) -> Vec<ReplayEntry> {
    let Some(base) = replays_dir(ac_root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    scan_dir(&base, "", &mut out);
    scan_dir(&base.join("temp"), "temp", &mut out);
    out.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| a.file_name.to_ascii_lowercase().cmp(&b.file_name.to_ascii_lowercase()))
    });
    out
}

/// Safely deletes a replay file after confirming it lives inside AC's `replay/` directory.
pub fn delete_replay(ac_root: &Path, target: &Path) -> Result<()> {
    let base = replays_dir(ac_root).context("AC Documents replay directory not found")?;
    let canon_base = base
        .canonicalize()
        .with_context(|| format!("missing replay directory {}", base.display()))?;
    let canon_target = target
        .canonicalize()
        .with_context(|| format!("missing replay file {}", target.display()))?;
    if !canon_target.starts_with(&canon_base) {
        bail!("refusing to delete file outside {}", canon_base.display());
    }
    if !canon_target.is_file() {
        bail!("not a file: {}", canon_target.display());
    }
    fs::remove_file(&canon_target)
        .with_context(|| format!("deleting {}", canon_target.display()))?;
    Ok(())
}

/// Format bytes as a compact human-readable string (`12.4 MB`).
pub fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}
