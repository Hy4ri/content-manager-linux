//! Assetto Corsa car setup (`.ini`) manager.
//!
//! AC stores user setups under:
//! `<Documents>/Assetto Corsa/setups/<car_id>/<track_id|generic>/<name>.ini`

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::{Context, Result, bail};

use crate::ini::IniFile;
use crate::paths;

/// One `.ini` car setup discovered on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupEntry {
    pub car_id: String,
    /// Folder name under the car directory (e.g. `"spa"`, `"monza"`, or `"generic"`).
    pub track_id: String,
    /// File stem without `.ini`.
    pub name: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub modified_secs: Option<u64>,
    pub sections_count: usize,
}

impl SetupEntry {
    pub fn is_generic(&self) -> bool {
        self.track_id.eq_ignore_ascii_case("generic")
    }
}

/// One differing key between two setup INI files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupDiffRow {
    pub section: String,
    pub key: String,
    pub left: Option<String>,
    pub right: Option<String>,
}

/// `<Documents>/Assetto Corsa/setups`.
pub fn setups_dir(ac_root: &Path) -> Option<PathBuf> {
    Some(paths::documents_ac_dir(ac_root)?.join("setups"))
}

/// Lists every `.ini` setup across all cars and tracks.
pub fn list_all(ac_root: &Path) -> Vec<SetupEntry> {
    let Some(root) = setups_dir(ac_root) else {
        return Vec::new();
    };
    list_from_dir(&root)
}

/// Lists setups matching `car_id`, optionally filtered to `track_id` (plus `generic`).
pub fn list_for(ac_root: &Path, car_id: &str, track_id: Option<&str>) -> Vec<SetupEntry> {
    let car_low = car_id.to_ascii_lowercase();
    let track_low = track_id.map(|t| t.to_ascii_lowercase());
    list_all(ac_root)
        .into_iter()
        .filter(|e| e.car_id.to_ascii_lowercase() == car_low)
        .filter(|e| match &track_low {
            Some(t) => e.is_generic() || e.track_id.to_ascii_lowercase() == *t,
            None => true,
        })
        .collect()
}

fn list_from_dir(root: &Path) -> Vec<SetupEntry> {
    let mut out = Vec::new();
    let Ok(cars) = fs::read_dir(root) else {
        return out;
    };
    for car_dir in cars.flatten() {
        let car_path = car_dir.path();
        if !car_path.is_dir() {
            continue;
        }
        let car_id = car_dir.file_name().to_string_lossy().into_owned();
        let Ok(tracks) = fs::read_dir(&car_path) else {
            continue;
        };
        for track_dir in tracks.flatten() {
            let track_path = track_dir.path();
            if !track_path.is_dir() {
                continue;
            }
            let track_id = track_dir.file_name().to_string_lossy().into_owned();
            let Ok(files) = fs::read_dir(&track_path) else {
                continue;
            };
            for file in files.flatten() {
                let p = file.path();
                if !p.is_file() {
                    continue;
                }
                let is_ini = p
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("ini"));
                if !is_ini {
                    continue;
                }
                let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                let meta = fs::metadata(&p).ok();
                let size_bytes = meta.as_ref().map_or(0, |m| m.len());
                let modified_secs = meta
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs());
                let sections_count = IniFile::load(&p).map_or(0, |i| i.sections().len());
                out.push(SetupEntry {
                    car_id: car_id.clone(),
                    track_id: track_id.clone(),
                    name: stem.to_owned(),
                    path: p,
                    size_bytes,
                    modified_secs,
                    sections_count,
                });
            }
        }
    }
    out.sort_by(|a, b| {
        a.car_id
            .to_ascii_lowercase()
            .cmp(&b.car_id.to_ascii_lowercase())
            .then_with(|| a.is_generic().cmp(&b.is_generic()))
            .then_with(|| {
                a.track_id
                    .to_ascii_lowercase()
                    .cmp(&b.track_id.to_ascii_lowercase())
            })
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    out
}

pub fn read_ini(path: &Path) -> Result<IniFile> {
    IniFile::load(path)
}

/// Computes key-level differences between two setup INI files.
pub fn diff_setups(left: &IniFile, right: &IniFile) -> Vec<SetupDiffRow> {
    let mut map_a: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut map_b: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut sections: BTreeSet<String> = BTreeSet::new();

    for s in left.sections() {
        sections.insert(s.name.clone());
        let entry = map_a.entry(s.name.clone()).or_default();
        for (k, v) in s.entries() {
            entry.insert(k.to_owned(), v.to_owned());
        }
    }
    for s in right.sections() {
        sections.insert(s.name.clone());
        let entry = map_b.entry(s.name.clone()).or_default();
        for (k, v) in s.entries() {
            entry.insert(k.to_owned(), v.to_owned());
        }
    }

    let mut rows = Vec::new();
    for sec in sections {
        let a = map_a.get(&sec);
        let b = map_b.get(&sec);
        let mut keys: BTreeSet<&String> = BTreeSet::new();
        if let Some(m) = a {
            keys.extend(m.keys());
        }
        if let Some(m) = b {
            keys.extend(m.keys());
        }
        for key in keys {
            let lv = a.and_then(|m| m.get(key));
            let rv = b.and_then(|m| m.get(key));
            if lv != rv {
                rows.push(SetupDiffRow {
                    section: sec.clone(),
                    key: key.clone(),
                    left: lv.cloned(),
                    right: rv.cloned(),
                });
            }
        }
    }
    rows
}

/// Strips path separators and unsafe filename characters from setup/folder names.
pub fn sanitize_name(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches(".ini").trim_end_matches(".INI");
    let cleaned: String = trimmed
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0' => '_',
            _ => c,
        })
        .collect();
    let cleaned = cleaned.trim_matches('.').trim().to_owned();
    if cleaned.is_empty() {
        "setup".into()
    } else {
        cleaned
    }
}

/// Imports an external `.ini` setup file into `setups/<car_id>/<track_id>/`.
pub fn import_setup(
    ac_root: &Path,
    source: &Path,
    car_id: &str,
    track_id: &str,
    name: Option<&str>,
) -> Result<PathBuf> {
    if !source.is_file() {
        bail!("file not found: {}", source.display());
    }
    let ext_ok = source
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("ini"));
    if !ext_ok {
        bail!("expected a .ini setup file: {}", source.display());
    }
    let base = setups_dir(ac_root).context("couldn't locate Assetto Corsa Documents folder")?;
    let car = sanitize_name(car_id);
    let track = {
        let t = track_id.trim();
        if t.is_empty() {
            "generic".to_owned()
        } else {
            sanitize_name(t)
        }
    };
    let stem = name
        .filter(|n| !n.trim().is_empty())
        .map(sanitize_name)
        .or_else(|| source.file_stem().and_then(|s| s.to_str()).map(sanitize_name))
        .unwrap_or_else(|| "setup".into());

    // Sanity check it parses as INI before importing.
    let parsed = IniFile::load(source)?;
    if parsed.sections().is_empty() {
        bail!("no INI sections found in {}", source.display());
    }

    let dir = base.join(car).join(track);
    fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let dest = dir.join(format!("{stem}.ini"));
    fs::copy(source, &dest)
        .with_context(|| format!("copying {} to {}", source.display(), dest.display()))?;
    Ok(dest)
}

/// Copies a setup `.ini` out to `dest_dir` with a shareable filename.
pub fn export_setup(entry: &SetupEntry, dest_dir: &Path) -> Result<PathBuf> {
    fs::create_dir_all(dest_dir).with_context(|| format!("creating {}", dest_dir.display()))?;
    let filename = format!(
        "{}__{}__{}.ini",
        sanitize_name(&entry.car_id),
        sanitize_name(&entry.track_id),
        sanitize_name(&entry.name)
    );
    let dest = dest_dir.join(filename);
    fs::copy(&entry.path, &dest)
        .with_context(|| format!("exporting {} to {}", entry.path.display(), dest.display()))?;
    Ok(dest)
}

/// Renames a setup `.ini` inside its current folder.
pub fn rename_setup(entry: &SetupEntry, new_name: &str) -> Result<PathBuf> {
    let parent = entry.path.parent().context("setup path has no parent")?;
    let stem = sanitize_name(new_name);
    let dest = parent.join(format!("{stem}.ini"));
    if dest == entry.path {
        return Ok(dest);
    }
    if dest.exists() {
        bail!("a setup named '{stem}' already exists in this folder");
    }
    fs::rename(&entry.path, &dest)
        .with_context(|| format!("renaming {} to {}", entry.path.display(), dest.display()))?;
    Ok(dest)
}

/// Deletes a setup `.ini` file from disk.
pub fn delete_setup(entry: &SetupEntry) -> Result<()> {
    fs::remove_file(&entry.path).with_context(|| format!("removing {}", entry.path.display()))?;
    Ok(())
}

/// Human-readable file size.
pub fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    }
}
