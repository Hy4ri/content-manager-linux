//! Post-race `out/race_out.json` parsing, session history, and personal bests.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ini::IniFile;
use crate::paths;
use crate::setups::SetupEntry;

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

/// `<Documents>/Assetto Corsa/personalbest.ini` written by Assetto Corsa.
pub fn personal_best_ini_path(ac_root: &Path) -> Option<PathBuf> {
    Some(paths::documents_ac_dir(ac_root)?.join("personalbest.ini"))
}

pub fn normalize_car_key(car: &str) -> String {
    car.trim().to_ascii_lowercase()
}

pub fn normalize_track_key(track: &str) -> String {
    track.trim().replace('/', "-").to_ascii_lowercase()
}

fn pb_key(car: &str, track: &str) -> String {
    format!("{}|{}", normalize_car_key(car), normalize_track_key(track))
}

fn parse_positive_ms(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if let Ok(ms) = trimmed.parse::<u64>() {
        return (ms > 0).then_some(ms);
    }
    let f = trimmed.parse::<f64>().ok()?;
    if !f.is_finite() || f <= 0.0 {
        return None;
    }
    let ms = f.round() as u64;
    (ms > 0).then_some(ms)
}

fn parse_ini_timestamp_secs(raw: &str) -> u64 {
    let trimmed = raw.trim();
    let val = if let Ok(v) = trimmed.parse::<u64>() {
        v
    } else if let Ok(f) = trimmed.parse::<f64>() {
        if f.is_finite() && f > 0.0 {
            f.round() as u64
        } else {
            0
        }
    } else {
        0
    };
    // AC's stock launcher writes JS Date.now() milliseconds; normalize to Unix seconds.
    if val >= 10_000_000_000 {
        val / 1000
    } else {
        val
    }
}

/// Parse Assetto Corsa's `personalbest.ini` (`[CAR@TRACK]` sections with `TIME` and `DATE`).
pub fn parse_personal_best_ini(text: &str) -> Vec<PersonalBest> {
    let ini = IniFile::parse(text);
    let mut dedup: BTreeMap<String, PersonalBest> = BTreeMap::new();

    for section in ini.sections() {
        let Some((raw_car, raw_track)) = section.name.split_once('@') else {
            continue;
        };
        if raw_track.contains('@') {
            continue;
        }
        let car = normalize_car_key(raw_car);
        let track = normalize_track_key(raw_track);
        if car.is_empty() || track.is_empty() {
            continue;
        }
        let mut best_lap_ms = None;
        let mut timestamp = 0u64;
        for (k, v) in section.entries() {
            if k.eq_ignore_ascii_case("time") {
                best_lap_ms = parse_positive_ms(v);
            } else if k.eq_ignore_ascii_case("date") {
                timestamp = parse_ini_timestamp_secs(v);
            }
        }
        let Some(ms) = best_lap_ms else {
            continue;
        };
        let key = pb_key(&car, &track);
        let replace = match dedup.get(&key) {
            Some(cur) => ms < cur.best_lap_ms || (ms == cur.best_lap_ms && timestamp > cur.timestamp),
            None => true,
        };
        if replace {
            dedup.insert(
                key,
                PersonalBest {
                    car,
                    track,
                    best_lap_ms: ms,
                    timestamp,
                    source: "personalbest_ini".into(),
                },
            );
        }
    }

    dedup.into_values().collect()
}

/// Load Assetto Corsa's `personalbest.ini` if present. Missing files return an empty list.
pub fn load_personal_best_ini(ac_root: &Path) -> Result<Vec<PersonalBest>> {
    let Some(path) = personal_best_ini_path(ac_root) else {
        return Ok(Vec::new());
    };
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    Ok(parse_personal_best_ini(&String::from_utf8_lossy(&bytes)))
}

/// Where a merged personal best entry originated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PbOrigin {
    PersonalBestIni,
    ResultsHistory,
    Both,
}

/// One merged `(car, track)` personal best record across `personalbest.ini` and cm-rs history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedPersonalBest {
    pub car: String,
    pub track: String,
    pub best_lap_ms: u64,
    pub timestamp: u64,
    pub source: String,
    pub origin: PbOrigin,
    pub sessions_count: u32,
    pub ini_best_ms: Option<u64>,
    pub history_best_ms: Option<u64>,
}

/// Merged personal bests and per-track leader times.
#[derive(Debug, Clone, Default)]
pub struct MergedPersonalBests {
    pub entries: Vec<MergedPersonalBest>,
    /// Fastest lap time in ms per normalized track key (`normalize_track_key`).
    pub track_records: BTreeMap<String, u64>,
    pub ini_count: usize,
    pub history_count: usize,
    pub ini_path: Option<PathBuf>,
    pub ini_error: Option<String>,
}

impl MergedPersonalBests {
    pub fn track_record_ms(&self, track: &str) -> Option<u64> {
        self.track_records.get(&normalize_track_key(track)).copied()
    }

    pub fn delta_to_track_best(&self, track: &str, lap_ms: u64) -> Option<u64> {
        let best = self.track_record_ms(track)?;
        Some(lap_ms.saturating_sub(best))
    }

    pub fn combo_pb_ms(&self, car: &str, track: &str) -> Option<u64> {
        let c = normalize_car_key(car);
        let t = normalize_track_key(track);
        self.entries
            .iter()
            .find(|e| normalize_car_key(&e.car) == c && normalize_track_key(&e.track) == t)
            .map(|e| e.best_lap_ms)
    }
}

/// Merge `ResultsStore` (saved PBs + session history) with entries parsed from `personalbest.ini`.
pub fn merge_personal_bests(
    store: &ResultsStore,
    ini_pbs: &[PersonalBest],
) -> MergedPersonalBests {
    struct Accum {
        car: String,
        track: String,
        ini_best: Option<(u64, u64)>,
        hist_best: Option<(u64, u64, String)>,
        sessions_count: u32,
    }

    let mut map: BTreeMap<String, Accum> = BTreeMap::new();

    for pb in store.personal_bests.values() {
        if pb.best_lap_ms == 0 || pb.car.trim().is_empty() || pb.track.trim().is_empty() {
            continue;
        }
        let key = pb_key(&pb.car, &pb.track);
        let entry = map.entry(key).or_insert_with(|| Accum {
            car: pb.car.trim().to_owned(),
            track: normalize_track_key(&pb.track),
            ini_best: None,
            hist_best: None,
            sessions_count: 0,
        });
        let replace = match &entry.hist_best {
            Some((cur_ms, cur_ts, _)) => {
                pb.best_lap_ms < *cur_ms || (pb.best_lap_ms == *cur_ms && pb.timestamp > *cur_ts)
            }
            None => true,
        };
        if replace {
            entry.hist_best = Some((pb.best_lap_ms, pb.timestamp, pb.source.clone()));
        }
    }

    for sess in &store.history {
        if sess.car.trim().is_empty() || sess.track.trim().is_empty() {
            continue;
        }
        let key = pb_key(&sess.car, &sess.track);
        if let Some(ms) = sess.best_lap_ms.filter(|&m| m > 0) {
            let entry = map.entry(key).or_insert_with(|| Accum {
                car: sess.car.trim().to_owned(),
                track: normalize_track_key(&sess.track),
                ini_best: None,
                hist_best: None,
                sessions_count: 0,
            });
            entry.sessions_count = entry.sessions_count.saturating_add(1);
            let replace = match &entry.hist_best {
                Some((cur_ms, cur_ts, _)) => {
                    ms < *cur_ms || (ms == *cur_ms && sess.timestamp > *cur_ts)
                }
                None => true,
            };
            if replace {
                entry.hist_best = Some((ms, sess.timestamp, sess.source.clone()));
            }
        } else if let Some(entry) = map.get_mut(&key) {
            entry.sessions_count = entry.sessions_count.saturating_add(1);
        }
    }

    let mut ini_count = 0usize;
    for pb in ini_pbs {
        if pb.best_lap_ms == 0 || pb.car.trim().is_empty() || pb.track.trim().is_empty() {
            continue;
        }
        ini_count += 1;
        let key = pb_key(&pb.car, &pb.track);
        let entry = map.entry(key).or_insert_with(|| Accum {
            car: pb.car.trim().to_owned(),
            track: normalize_track_key(&pb.track),
            ini_best: None,
            hist_best: None,
            sessions_count: 0,
        });
        let replace = match entry.ini_best {
            Some((cur_ms, cur_ts)) => {
                pb.best_lap_ms < cur_ms || (pb.best_lap_ms == cur_ms && pb.timestamp > cur_ts)
            }
            None => true,
        };
        if replace {
            entry.ini_best = Some((pb.best_lap_ms, pb.timestamp));
        }
    }

    let mut entries = Vec::with_capacity(map.len());
    let mut track_records: BTreeMap<String, u64> = BTreeMap::new();
    let mut history_count = 0usize;

    for acc in map.into_values() {
        let (best_lap_ms, timestamp, source, origin) = match (&acc.ini_best, &acc.hist_best) {
            (Some((ini_ms, ini_ts)), Some((hist_ms, hist_ts, hist_src))) => {
                history_count += 1;
                if ini_ms < hist_ms {
                    (*ini_ms, *ini_ts, "personalbest_ini".to_owned(), PbOrigin::Both)
                } else if hist_ms < ini_ms {
                    (*hist_ms, *hist_ts, hist_src.clone(), PbOrigin::Both)
                } else {
                    let ts = (*hist_ts).max(*ini_ts);
                    let src = if hist_src.is_empty() {
                        "personalbest_ini".to_owned()
                    } else {
                        hist_src.clone()
                    };
                    (*hist_ms, ts, src, PbOrigin::Both)
                }
            }
            (Some((ini_ms, ini_ts)), None) => {
                (*ini_ms, *ini_ts, "personalbest_ini".to_owned(), PbOrigin::PersonalBestIni)
            }
            (None, Some((hist_ms, hist_ts, hist_src))) => {
                history_count += 1;
                (*hist_ms, *hist_ts, hist_src.clone(), PbOrigin::ResultsHistory)
            }
            (None, None) => continue,
        };

        let track_key = normalize_track_key(&acc.track);
        track_records
            .entry(track_key)
            .and_modify(|cur| *cur = (*cur).min(best_lap_ms))
            .or_insert(best_lap_ms);

        entries.push(MergedPersonalBest {
            car: acc.car,
            track: acc.track,
            best_lap_ms,
            timestamp,
            source,
            origin,
            sessions_count: acc.sessions_count,
            ini_best_ms: acc.ini_best.map(|(ms, _)| ms),
            history_best_ms: acc.hist_best.map(|(ms, _, _)| ms),
        });
    }

    entries.sort_by(|a, b| {
        normalize_track_key(&a.track)
            .cmp(&normalize_track_key(&b.track))
            .then_with(|| a.best_lap_ms.cmp(&b.best_lap_ms))
            .then_with(|| normalize_car_key(&a.car).cmp(&normalize_car_key(&b.car)))
    });

    MergedPersonalBests {
        entries,
        track_records,
        ini_count,
        history_count,
        ini_path: None,
        ini_error: None,
    }
}

/// Load `personalbest.ini` (when `ac_root` is provided) and merge it with `store`.
pub fn load_merged_personal_bests(
    store: &ResultsStore,
    ac_root: Option<&Path>,
) -> MergedPersonalBests {
    let ini_path = ac_root.and_then(personal_best_ini_path);
    let (ini_pbs, ini_error) = match ac_root {
        Some(root) => match load_personal_best_ini(root) {
            Ok(list) => (list, None),
            Err(e) => (Vec::new(), Some(format!("{e:#}"))),
        },
        None => (Vec::new(), None),
    };
    let mut merged = merge_personal_bests(store, &ini_pbs);
    merged.ini_path = ini_path;
    merged.ini_error = ini_error;
    merged
}

/// How closely a setup file matches a `(car, track)` combo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupMatchKind {
    TrackSpecific,
    Generic,
}

/// Returns whether `setup` applies to `(car_id, track_id)`.
/// `resolved_base_track` is the installed track folder ID when known (e.g.
/// `"ks_black_cat_county"` for `"ks_black_cat_county-layout_int"`).
pub fn setup_match_kind(
    setup: &SetupEntry,
    car_id: &str,
    track_id: &str,
    resolved_base_track: Option<&str>,
) -> Option<SetupMatchKind> {
    if !setup.car_id.eq_ignore_ascii_case(car_id.trim()) {
        return None;
    }
    if setup.is_generic() {
        return Some(SetupMatchKind::Generic);
    }
    let setup_track = setup.track_id.trim().to_ascii_lowercase();
    if let Some(base) = resolved_base_track
        && setup_track == base.trim().to_ascii_lowercase()
    {
        return Some(SetupMatchKind::TrackSpecific);
    }
    let pb_track = normalize_track_key(track_id);
    if setup_track == pb_track || pb_track.starts_with(&format!("{setup_track}-")) {
        return Some(SetupMatchKind::TrackSpecific);
    }
    None
}

/// Returns setups linked to `(car_id, track_id)`, track-specific first, then generic.
pub fn linked_setups<'a>(
    setups: &'a [SetupEntry],
    car_id: &str,
    track_id: &str,
    resolved_base_track: Option<&str>,
) -> Vec<(&'a SetupEntry, SetupMatchKind)> {
    let mut matched: Vec<(&'a SetupEntry, SetupMatchKind)> = setups
        .iter()
        .filter_map(|s| {
            setup_match_kind(s, car_id, track_id, resolved_base_track).map(|kind| (s, kind))
        })
        .collect();
    matched.sort_by(|(a, ak), (b, bk)| {
        let a_gen = matches!(ak, SetupMatchKind::Generic);
        let b_gen = matches!(bk, SetupMatchKind::Generic);
        a_gen
            .cmp(&b_gen)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    matched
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

/// Format a positive lap-time delta in milliseconds (`+0.842s` or `+1:12.482`).
pub fn format_delta_ms(delta_ms: u64) -> String {
    let total_secs = delta_ms / 1000;
    let millis = delta_ms % 1000;
    if total_secs < 60 {
        format!("+{total_secs}.{millis:03}s")
    } else {
        let mins = total_secs / 60;
        let secs = total_secs % 60;
        format!("+{mins}:{secs:02}.{millis:03}")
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
