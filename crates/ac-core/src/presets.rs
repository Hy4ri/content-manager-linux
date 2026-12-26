//! Saved Quick Drive presets, kept in `<config dir>/cm-rs/presets.toml`.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::race::{Mode, QuickDrive};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub id: String,
    pub name: String,
    pub quick_drive: QuickDrive,
    #[serde(default)]
    pub created_at: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct File {
    #[serde(default)]
    presets: Vec<Preset>,
}

pub fn path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("cm-rs").join("presets.toml"))
}

/// Builds a new preset with a unique id and current unix timestamp.
pub fn new_preset(name: impl Into<String>, quick_drive: QuickDrive) -> Preset {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let name = name.into().trim().to_owned();
    let id = format!("{}-{}", now.as_secs(), now.subsec_millis());
    Preset {
        id,
        name: if name.is_empty() {
            format!("{} @ {}", quick_drive.car_id, quick_drive.track_id)
        } else {
            name
        },
        quick_drive,
        created_at: now.as_secs(),
    }
}

/// Short human-readable label for a preset's session mode.
pub fn mode_summary(mode: &Mode) -> String {
    match mode {
        Mode::Practice { minutes: 0 } => "Practice".into(),
        Mode::Practice { minutes } => format!("Practice · {minutes}m"),
        Mode::Hotlap => "Hotlap".into(),
        Mode::TrackDay { minutes: 0, opponents, .. } => format!("Track Day · {opponents} AI"),
        Mode::TrackDay { minutes, opponents, .. } => format!("Track Day · {minutes}m · {opponents} AI"),
        Mode::Race { laps, opponents, .. } => format!("Race · {laps}L · {opponents} AI"),
        Mode::RaceWeekend { practice_minutes: 0, qualifying_minutes, laps, opponents, .. } => {
            format!("Weekend · Q{qualifying_minutes}m · {laps}L · {opponents} AI")
        }
        Mode::RaceWeekend { practice_minutes, qualifying_minutes, laps, opponents, .. } => {
            format!("Weekend · P{practice_minutes}/Q{qualifying_minutes}m · {laps}L · {opponents} AI")
        }
        Mode::Drift { .. } => "Drift".into(),
        Mode::Drag { matches, .. } => format!("Drag · {matches} runs"),
    }
}

/// Formats seconds-since-midnight as `HH:MM` (allowing `24:00` at the end of the 24h slider).
pub fn time_summary(seconds: u32) -> String {
    if seconds >= 24 * 3600 {
        return "24:00".into();
    }
    let h = seconds / 3600;
    let m = (seconds % 3600) / 60;
    format!("{h:02}:{m:02}")
}

/// A missing file yields an empty list. A file that doesn't parse is an error,
/// so callers never overwrite a hand-edited file with an empty list.
pub fn load() -> Result<Vec<Preset>> {
    load_from(&path().context("no config directory")?)
}

pub fn save(items: &[Preset]) -> Result<()> {
    save_to(&path().context("no config directory")?, items)
}

fn load_from(p: &Path) -> Result<Vec<Preset>> {
    match fs::read_to_string(p) {
        Ok(text) => {
            let file: File =
                toml::from_str(&text).with_context(|| format!("reading {}", p.display()))?;
            Ok(file.presets)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e).with_context(|| format!("reading {}", p.display())),
    }
}

fn save_to(p: &Path, items: &[Preset]) -> Result<()> {
    use std::io::Write;
    if p.exists() {
        load_from(p)?;
    }
    let parent = p.parent().context("presets path has no parent")?;
    fs::create_dir_all(parent)?;
    let text = toml::to_string_pretty(&File {
        presets: items.to_vec(),
    })?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(text.as_bytes())?;
    temp.as_file().sync_all()?;
    temp.persist(p)
        .with_context(|| format!("writing {}", p.display()))?;
    Ok(())
}
