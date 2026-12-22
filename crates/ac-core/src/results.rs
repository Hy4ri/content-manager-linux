//! Post-race `out/race_out.json` parsing, session history, and personal bests.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::paths;

const MAX_HISTORY: usize = 500;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionResult {
    pub timestamp: u64,
    pub source: String,
    pub track: String,
    pub car: String,
    #[serde(default)]
    pub session_name: String,
    #[serde(default)]
    pub session_type: Option<i64>,
    #[serde(default)]
    pub best_lap_ms: Option<u64>,
    #[serde(default)]
    pub position: Option<u32>,
    #[serde(default)]
    pub laps: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersonalBest {
    pub car: String,
    pub track: String,
    pub best_lap_ms: u64,
    pub timestamp: u64,
    #[serde(default)]
    pub source: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ResultsStore {
    pub history: Vec<SessionResult>,
    pub personal_bests: BTreeMap<String, PersonalBest>,
}

pub fn store_path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("cm-rs").join("results.json"))
}

pub fn race_out_path(ac_root: &Path) -> Option<PathBuf> {
    Some(paths::documents_ac_dir(ac_root)?.join("out").join("race_out.json"))
}

pub fn race_out_mtime(ac_root: &Path) -> Option<SystemTime> {
    fs::metadata(race_out_path(ac_root)?).ok()?.modified().ok()
}

fn pb_key(car: &str, track: &str) -> String {
    format!("{}|{}", car.trim().to_ascii_lowercase(), track.trim().to_ascii_lowercase())
}

fn unix_secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Extract player car 0 best lap time in milliseconds from a `race_out.json` value.
pub fn best_lap_from_value(result: &Value) -> Option<u64> {
    let mut best: Option<f64> = None;
    if let Some(extras) = result.get("extras").and_then(Value::as_array) {
        for x in extras {
            if x.get("name").and_then(Value::as_str) == Some("bestlap")
                && let Some(t) = x.get("time").and_then(Value::as_f64)
                && t > 0.0
            {
                best = Some(match best {
                    Some(cur) => cur.min(t),
                    None => t,
                });
            }
        }
    }
    if best.is_none()
        && let Some(sessions) = result.get("sessions").and_then(Value::as_array)
    {
        for sess in sessions {
            if let Some(bls) = sess.get("bestLaps").and_then(Value::as_array) {
                for b in bls {
                    if b.get("car").and_then(Value::as_u64) == Some(0)
                        && let Some(t) = b.get("time").and_then(Value::as_f64)
                        && t > 0.0
                    {
                        best = Some(match best {
                            Some(cur) => cur.min(t),
                            None => t,
                        });
                    }
                }
            }
        }
    }
    best.map(|t| t.round() as u64).filter(|&ms| ms > 0)
}

/// Parse an AC `race_out.json` payload into a summary record.
pub fn parse_race_out(data: &Value, source: &str, timestamp: u64) -> Option<SessionResult> {
    let track = data.get("track").and_then(Value::as_str)?.trim().to_owned();
    let car = data
        .get("players")
        .and_then(Value::as_array)
        .and_then(|p| p.first())
        .and_then(|p| p.get("car"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();
    if track.is_empty() && car.is_empty() {
        return None;
    }

    let sessions = data.get("sessions").and_then(Value::as_array);
    let last_sess = sessions.and_then(|s| s.last());
    let session_name = last_sess
        .and_then(|s| s.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();
    let session_type = last_sess.and_then(|s| s.get("type")).and_then(Value::as_i64);

    let best_lap_ms = best_lap_from_value(data);

    let mut position = None;
    let mut laps = None;
    if let Some(sess) = last_sess {
        if let Some(rr) = sess.get("raceResult").and_then(Value::as_array) {
            if let Some(idx) = rr.iter().position(|v| v.as_u64() == Some(0)) {
                position = Some(idx as u32 + 1);
            }
        }
        if let Some(lap_counts) = sess.get("lapsCount").and_then(Value::as_array) {
            laps = lap_counts.first().and_then(Value::as_u64).map(|n| n as u32);
        } else if let Some(all_laps) = sess.get("laps").and_then(Value::as_array) {
            let count = all_laps
                .iter()
                .filter(|l| l.get("car").and_then(Value::as_u64) == Some(0))
                .count();
            if count > 0 {
                laps = Some(count as u32);
            }
        }
    }

    Some(SessionResult {
        timestamp,
        source: source.to_owned(),
        track,
        car,
        session_name,
        session_type,
        best_lap_ms,
        position,
        laps,
    })
}

/// Format milliseconds as `M:SS.mmm` (or `H:MM:SS.mmm` for long laps).
pub fn format_lap_ms(ms: u64) -> String {
    let total_secs = ms / 1000;
    let millis = ms % 1000;
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    if mins >= 60 {
        format!("{}:{:02}:{:02}.{:03}", mins / 60, mins % 60, secs, millis)
    } else {
        format!("{mins}:{secs:02}.{millis:03}")
    }
}

/// Format a Unix epoch second timestamp as a short readable string (`YYYY-MM-DD HH:MM`).
pub fn format_timestamp(ts: u64) -> String {
    if ts == 0 {
        return "-".into();
    }
    // Howard Hinnant civil-from-days algorithm (UTC).
    let days = (ts / 86_400) as i64;
    let tod = ts % 86_400;
    let hour = tod / 3600;
    let min = (tod % 3600) / 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02} {hour:02}:{min:02}")
}

impl ResultsStore {
    pub fn load() -> Result<Self> {
        let Some(p) = store_path() else {
            return Ok(Self::default());
        };
        Self::load_from(&p)
    }

    pub fn load_from(p: &Path) -> Result<Self> {
        match fs::read_to_string(p) {
            Ok(text) => serde_json::from_str(&text)
                .with_context(|| format!("reading {}", p.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("reading {}", p.display())),
        }
    }

    pub fn save(&self) -> Result<()> {
        let p = store_path().context("no config directory")?;
        self.save_to(&p)
    }

    pub fn save_to(&self, p: &Path) -> Result<()> {
        let parent = p.parent().context("results path has no parent")?;
        fs::create_dir_all(parent)?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        temp.write_all(&serde_json::to_vec_pretty(self)?)?;
        temp.as_file().sync_all()?;
        temp.persist(p)
            .with_context(|| format!("writing {}", p.display()))?;
        Ok(())
    }

    /// Record a parsed session result. Returns `true` if it set a new personal best.
    pub fn record(&mut self, entry: SessionResult) -> bool {
        let mut is_new_pb = false;
        if let Some(ms) = entry.best_lap_ms {
            if !entry.car.is_empty() && !entry.track.is_empty() {
                let key = pb_key(&entry.car, &entry.track);
                let replace = match self.personal_bests.get(&key) {
                    Some(cur) => ms < cur.best_lap_ms,
                    None => true,
                };
                if replace {
                    is_new_pb = true;
                    self.personal_bests.insert(
                        key,
                        PersonalBest {
                            car: entry.car.clone(),
                            track: entry.track.clone(),
                            best_lap_ms: ms,
                            timestamp: entry.timestamp,
                            source: entry.source.clone(),
                        },
                    );
                }
            }
        }
        self.history.insert(0, entry);
        if self.history.len() > MAX_HISTORY {
            self.history.truncate(MAX_HISTORY);
        }
        is_new_pb
    }

    /// Personal bests sorted by track, then fastest lap.
    pub fn sorted_pbs(&self) -> Vec<&PersonalBest> {
        let mut list: Vec<&PersonalBest> = self.personal_bests.values().collect();
        list.sort_by(|a, b| {
            a.track
                .to_ascii_lowercase()
                .cmp(&b.track.to_ascii_lowercase())
                .then_with(|| a.best_lap_ms.cmp(&b.best_lap_ms))
        });
        list
    }
}

/// If `out/race_out.json` was updated since `began` (and differs from `previous_mtime`),
/// parse and persist it into `ResultsStore`.
pub fn capture_if_new(
    ac_root: &Path,
    previous_mtime: Option<SystemTime>,
    began: SystemTime,
    source: &str,
) -> Result<Option<(SessionResult, bool)>> {
    let Some(path) = race_out_path(ac_root) else {
        return Ok(None);
    };
    let meta = match fs::metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("stat {}", path.display())),
    };
    let modified = meta.modified()?;
    if Some(modified) == previous_mtime || modified < began {
        return Ok(None);
    }
    let data: Value = serde_json::from_slice(
        &fs::read(&path).with_context(|| format!("reading {}", path.display()))?,
    )?;
    let Some(entry) = parse_race_out(&data, source, unix_secs(modified)) else {
        return Ok(None);
    };
    let mut store = ResultsStore::load().unwrap_or_default();
    let is_pb = store.record(entry.clone());
    store.save()?;
    Ok(Some((entry, is_pb)))
}
