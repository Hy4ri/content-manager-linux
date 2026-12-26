//! Building `race.ini` for offline sessions, following AcTools `Game.cs`.

use serde::{Deserialize, Serialize};

use crate::ini::IniFile;

/// AC's `SESSION_n/TYPE` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SessionType {
    Practice = 1,
    Qualification = 2,
    Race = 3,
    Hotlap = 4,
    TimeAttack = 5,
    Drift = 6,
    Drag = 7,
}

/// Spawn point used for Drift sessions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriftStart {
    #[default]
    Pit,
    Start,
}

impl DriftStart {
    pub fn spawn_set(self) -> &'static str {
        match self {
            Self::Pit => "PIT",
            Self::Start => "START",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Pit => "Pit lane",
            Self::Start => "Starting line",
        }
    }
}

fn default_opponents() -> u32 {
    7
}

fn default_ai_level() -> u32 {
    95
}

fn default_laps() -> u32 {
    5
}

fn default_weekend_practice() -> u32 {
    15
}

fn default_weekend_qualifying() -> u32 {
    15
}

fn default_drag_matches() -> u32 {
    10
}

fn default_time_multiplier() -> f64 {
    1.0
}

fn default_temp_coeff() -> f64 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Mode {
    Practice {
        minutes: u32,
    },
    Hotlap,
    TrackDay {
        #[serde(default)]
        minutes: u32,
        #[serde(default = "default_opponents")]
        opponents: u32,
        #[serde(default = "default_ai_level")]
        ai_level: u32,
    },
    Race {
        laps: u32,
        opponents: u32,
        ai_level: u32,
        starting_position: u32,
    },
    RaceWeekend {
        #[serde(default = "default_weekend_practice")]
        practice_minutes: u32,
        #[serde(default = "default_weekend_qualifying")]
        qualifying_minutes: u32,
        #[serde(default = "default_laps")]
        laps: u32,
        #[serde(default = "default_opponents")]
        opponents: u32,
        #[serde(default = "default_ai_level")]
        ai_level: u32,
    },
    Drift {
        #[serde(default)]
        start: DriftStart,
    },
    Drag {
        #[serde(default = "default_drag_matches")]
        matches: u32,
        #[serde(default = "default_ai_level")]
        ai_level: u32,
    },
}

impl Default for Mode {
    fn default() -> Self {
        Mode::Practice { minutes: 0 }
    }
}

impl Mode {
    pub fn has_ai(&self) -> bool {
        matches!(
            self,
            Mode::TrackDay { .. } | Mode::Race { .. } | Mode::RaceWeekend { .. } | Mode::Drag { .. }
        )
    }

    pub fn ai_level(&self) -> u32 {
        match *self {
            Mode::TrackDay { ai_level, .. }
            | Mode::Race { ai_level, .. }
            | Mode::RaceWeekend { ai_level, .. }
            | Mode::Drag { ai_level, .. } => ai_level,
            _ => 100,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Conditions {
    /// Seconds since midnight. Stock AC accepts 08:00-18:00; CSP `CONDITIONS_24H` unlocks 00:00-24:00.
    pub time_seconds: u32,
    pub ambient_c: f64,
    pub weather_id: String,
    #[serde(default = "default_time_multiplier")]
    pub time_multiplier: f64,
    /// Road temperature coefficient from `weather.ini` (`TEMPERATURE_COEFF`).
    #[serde(default = "default_temp_coeff")]
    pub weather_temp_coeff: f64,
    /// When true, allow full 00:00-24:00 CSP sun angle range without clamping to 08:00-18:00.
    pub csp_24h: bool,
    /// Active CSP WeatherFX controller ID (`__CM_WEATHER_CONTROLLER`), e.g. `"base"`, `"base-live"`, `"pure"`, `"sol"`.
    pub weather_controller: Option<String>,
    /// Selected CSP `ac.WeatherType` ID (`__CM_WEATHER_TYPE`) when using a WeatherFX controller.
    pub csp_weather_type: Option<i32>,
}

impl Default for Conditions {
    fn default() -> Self {
        Self {
            time_seconds: 13 * 3600,
            ambient_c: 26.0,
            weather_id: "3_clear".into(),
            time_multiplier: 1.0,
            weather_temp_coeff: 1.0,
            csp_24h: false,
            weather_controller: None,
            csp_weather_type: None,
        }
    }
}

/// Stock AC time-of-day bounds (08:00 to 18:00).
pub const TIME_MIN: u32 = 8 * 3600;
pub const TIME_MAX: u32 = 18 * 3600;

/// Full 24-hour CSP time-of-day bounds (00:00 to 24:00).
pub const TIME_MIN_24H: u32 = 0;
pub const TIME_MAX_24H: u32 = 24 * 3600;

pub fn sun_angle(seconds: f64) -> f64 {
    16.0 * (seconds - 46800.0) / 3600.0
}

/// Content Manager's road temperature estimate (`GetRoadTemperature`).
pub fn road_temperature(seconds: f64, ambient: f64, weather_coefficient: f64) -> f64 {
    let (min, max) = (TIME_MIN as f64, TIME_MAX as f64);
    if seconds < min || seconds > max {
        let a = road_temperature(min, ambient, weather_coefficient);
        let b = road_temperature(max, ambient, weather_coefficient);
        let span = (max - 86400.0) - min;
        let s = if seconds > max { seconds - 86400.0 } else { seconds };
        return a + (b - a) * (s - min) / span;
    }
    let t = (seconds / 3600.0 - 7.0) * 0.04167;
    let w = if weather_coefficient == 0.0 { 1.0 } else { weather_coefficient };
    ambient
        * (1.0
            + 5.33332
                * w
                * (1.0 - t)
                * ((-6.0 * t).exp() * (6.0 * t).sin() + 0.25)
                * (0.9 * t).sin())
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Opponent {
    pub car_id: String,
    pub skin_id: String,
    pub driver_name: String,
    pub nationality: String,
    /// Per-car AI strength (50..=100). `None` inherits the session's `ai_level`.
    pub ai_level: Option<u32>,
    /// Per-car AI aggression (0..=100). `None` inherits `QuickDrive::ai_aggression`.
    pub ai_aggression: Option<u32>,
    /// Extra ballast in kilograms (0..=1000).
    pub ballast: u32,
    /// Air restrictor in percent (0..=100).
    pub restrictor: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct QuickDrive {
    pub car_id: String,
    pub skin_id: String,
    pub track_id: String,
    pub layout_id: Option<String>,
    pub driver_name: String,
    pub nationality: String,
    pub mode: Mode,
    pub conditions: Conditions,
    pub penalties: bool,
    pub fixed_setup: bool,
    pub use_mph: bool,
    /// Session-wide default AI aggression (0..=100) for opponents without a per-car override.
    pub ai_aggression: u32,
    /// True when `opponents` is a user-curated multi-car grid rather than auto-generated same-car AI.
    pub custom_grid: bool,
    /// Filled in by the caller for AI modes (see [`pick_opponents`]).
    pub opponents: Vec<Opponent>,
}

/// AI names used when the caller does not supply any.
const AI_NAMES: &[(&str, &str)] = &[
    ("Marco Rossi", "ITA"), ("James Walker", "GBR"), ("Lukas Becker", "GER"),
    ("Pierre Martin", "FRA"), ("Carlos Ruiz", "ESP"), ("Kenji Sato", "JPN"),
    ("Daan de Vries", "NED"), ("Ethan Miller", "USA"), ("Mateus Silva", "BRA"),
    ("Mikko Laine", "FIN"), ("Liam O'Brien", "IRL"), ("Anders Berg", "SWE"),
    ("Tomasz Nowak", "POL"), ("Lucas Moreau", "BEL"), ("Jack Taylor", "AUS"),
    ("Nico Weber", "AUT"), ("Ivan Petrov", "RUS"), ("Luca Bianchi", "SUI"),
    ("Matteo Conti", "ITA"), ("Oliver Bennett", "GBR"), ("Felix Wagner", "GER"),
    ("Hugo Laurent", "FRA"), ("Diego Morales", "ESP"), ("Haruto Tanaka", "JPN"),
];

/// Returns a deterministic `(driver_name, nation_code)` pair for AI slot `index`.
pub fn ai_driver_identity(index: usize) -> (&'static str, &'static str) {
    AI_NAMES[index % AI_NAMES.len()]
}

/// Same car as the player, cycling through its other skins.
pub fn pick_opponents(car_id: &str, player_skin: &str, skins: &[String], count: u32) -> Vec<Opponent> {
    let pool: Vec<&String> = {
        let others: Vec<&String> = skins.iter().filter(|s| *s != player_skin).collect();
        if others.is_empty() { skins.iter().collect() } else { others }
    };
    (0..count as usize)
        .map(|i| {
            let (name, nat) = ai_driver_identity(i);
            Opponent {
                car_id: car_id.to_owned(),
                skin_id: pool.get(i % pool.len().max(1)).map(|s| s.to_string()).unwrap_or_default(),
                driver_name: name.to_owned(),
                nationality: nat.to_owned(),
                ai_level: None,
                ai_aggression: None,
                ballast: 0,
                restrictor: 0,
            }
        })
        .collect()
}

fn write_session(
    file: &mut IniFile,
    index: usize,
    name: &str,
    kind: SessionType,
    minutes: Option<u32>,
    laps: Option<u32>,
    spawn: &str,
) {
    let s = file.section_mut(&format!("SESSION_{index}"));
    s.set("NAME", name);
    s.set("TYPE", kind as u8);
    if let Some(m) = minutes {
        s.set("DURATION_MINUTES", m);
    }
    if let Some(l) = laps {
        s.set("LAPS", l);
    }
    s.set("SPAWN_SET", spawn);
}

fn write_opponents(file: &mut IniFile, opponents: &[Opponent], default_ai: u32, default_aggr: u32) {
    for (i, o) in opponents.iter().enumerate() {
        let c = file.section_mut(&format!("CAR_{}", i + 1));
        c.set("MODEL", o.car_id.to_lowercase());
        c.set("SKIN", o.skin_id.to_lowercase());
        c.set("SETUP", "");
        c.set("MODEL_CONFIG", "");
        c.set("AI_LEVEL", o.ai_level.unwrap_or(default_ai).clamp(50, 100));
        c.set("AI_AGGRESSION", o.ai_aggression.unwrap_or(default_aggr).clamp(0, 100));
        c.set("DRIVER_NAME", &o.driver_name);
        c.set("BALLAST", o.ballast.min(1000));
        c.set("RESTRICTOR", o.restrictor.min(100));
        c.set("NATIONALITY", &o.nationality);
        c.set("NATION_CODE", &o.nationality);
    }
}

/// Mirrors `Game.ClearUpIniFile`: turns off replay/online/benchmark modes and
/// removes per-session sections left by previous launches.
pub fn clear_up(file: &mut IniFile) {
    file.section_mut("BENCHMARK").set_bool("ACTIVE", false);
    file.section_mut("REPLAY").set_bool("ACTIVE", false);
    let remote = file.section_mut("REMOTE");
    remote.set_bool("ACTIVE", false);
    // A server password from the last online session must not stay in the file.
    remote.set("PASSWORD", "");
    remote.remove("__FEATURES");
    remote.remove("__CM_EXTENDED");
    file.section_mut("RESTART").set_bool("ACTIVE", false);
    file.section_mut("__PREVIEW_GENERATION").set_bool("ACTIVE", false);
    let lighting = file.section_mut("LIGHTING");
    for k in [
        "__CM_WEATHER_TYPE",
        "__CM_WEATHER_CONTROLLER",
        "__CM_DATE",
        "__CM_DATE_USE_TIME",
        "__CM_WEATHER_HUMIDITY",
        "__CM_WEATHER_PRESSURE",
        "__CM_UNCLAMPED_SUN_ANGLE",
        "__TRACK_GEOTAG_LAT",
        "__TRACK_GEOTAG_LONG",
        "__TRACK_TIMEZONE_BASE_OFFSET",
        "__TRACK_TIMEZONE_DTS",
    ] {
        lighting.remove(k);
    }
    file.section_mut("RACE").remove("__CM_CUSTOM_MODE");
    file.section_mut("OPTIONS").remove("__BACKGROUND_IMAGE");
    file.remove_numbered("CAR", 1);
    file.remove_numbered("SESSION", 0);
    file.remove_numbered("CONDITION", 0);
    file.remove_section("EVENT");
    file.remove_section("SPECIAL_EVENT");
}

/// Configures `race.ini` to launch a saved replay file.
pub fn apply_replay(file: &mut IniFile, filename: &str) {
    clear_up(file);
    let replay = file.section_mut("REPLAY");
    replay.set_bool("ACTIVE", true);
    replay.set("FILENAME", filename);
}

/// Applies a quick-drive setup on top of an existing race.ini (so unknown
/// keys AC or CSP rely on are kept).
pub fn apply(file: &mut IniFile, q: &QuickDrive) {
    clear_up(file);

    let header = file.section_mut("HEADER");
    header.set("VERSION", 2);
    header.set("__CM_FEATURE_SET", 2);
    file.section_mut("LAP_INVALIDATOR").set("ALLOWED_TYRES_OUT", -1);

    let race = file.section_mut("RACE");
    race.set("MODEL", q.car_id.to_lowercase());
    race.set("MODEL_CONFIG", "");
    race.set("SKIN", &q.skin_id);
    race.set("TRACK", q.track_id.to_lowercase());
    race.set("CONFIG_TRACK", q.layout_id.as_deref().unwrap_or("").to_lowercase());
    race.set("CARS", 1);
    race.set("AI_LEVEL", 100);
    race.set_bool("DRIFT_MODE", false);
    race.set_bool("FIXED_SETUP", q.fixed_setup);
    race.set_bool("PENALTIES", q.penalties);
    race.set("JUMP_START_PENALTY", 0);
    race.remove("RACE_LAPS");

    let car0 = file.section_mut("CAR_0");
    *car0 = crate::ini::Section::new("CAR_0");
    car0.set("SETUP", "");
    car0.set("SKIN", q.skin_id.to_lowercase());
    car0.set("MODEL", "-");
    car0.set("MODEL_CONFIG", "");
    car0.set("BALLAST", 0);
    car0.set("RESTRICTOR", 0);
    car0.set("DRIVER_NAME", &q.driver_name);
    car0.set("NATIONALITY", &q.nationality);
    car0.set("NATION_CODE", &q.nationality);
    file.section_mut("OPTIONS").set_bool("USE_MPH", q.use_mph);

    let ghost = file.section_mut("GHOST_CAR");
    ghost.set_bool("RECORDING", false);
    ghost.set_bool("PLAYING", false);
    ghost.set("SECONDS_ADVANTAGE", 0);
    ghost.set_bool("LOAD", false);
    ghost.set("FILE", "");
    ghost.set_bool("ENABLED", false);

    let (virtual_laps, max_laps, starting_laps) = match q.mode {
        Mode::Practice { .. } | Mode::TrackDay { .. } | Mode::RaceWeekend { .. } => (10, 30, 0),
        _ => (10, 1, 1),
    };
    let groove = file.section_mut("GROOVE");
    groove.set("VIRTUAL_LAPS", virtual_laps);
    groove.set("MAX_LAPS", max_laps);
    groove.set("STARTING_LAPS", starting_laps);

    match &q.mode {
        Mode::Practice { minutes } => {
            write_session(file, 0, "Practice", SessionType::Practice, Some(*minutes), None, "PIT");
        }
        Mode::Hotlap => {
            write_session(file, 0, "Hotlap", SessionType::Hotlap, Some(0), None, "HOTLAP_START");
        }
        Mode::TrackDay { minutes, ai_level, .. } => {
            let race = file.section_mut("RACE");
            race.set("CARS", q.opponents.len() + 1);
            race.set("AI_LEVEL", ai_level);
            write_session(file, 0, "Track Day", SessionType::Practice, Some(*minutes), None, "PIT");
            write_opponents(file, &q.opponents, *ai_level, q.ai_aggression);
        }
        Mode::Race { laps, ai_level, starting_position, .. } => {
            let race = file.section_mut("RACE");
            race.set("CARS", q.opponents.len() + 1);
            race.set("AI_LEVEL", ai_level);
            race.set("RACE_LAPS", laps);
            write_session(file, 0, "Quick Race", SessionType::Race, Some(0), Some(*laps), "START");
            file.section_mut("SESSION_0")
                .set("STARTING_POSITION", (*starting_position).clamp(1, q.opponents.len() as u32 + 1));
            write_opponents(file, &q.opponents, *ai_level, q.ai_aggression);
        }
        Mode::RaceWeekend { practice_minutes, qualifying_minutes, laps, ai_level, .. } => {
            let race = file.section_mut("RACE");
            race.set("CARS", q.opponents.len() + 1);
            race.set("AI_LEVEL", ai_level);
            race.set("RACE_LAPS", laps);
            let mut idx = 0usize;
            if *practice_minutes > 0 {
                write_session(file, idx, "Practice", SessionType::Practice, Some(*practice_minutes), None, "PIT");
                idx += 1;
            }
            write_session(
                file,
                idx,
                "Qualifying",
                SessionType::Qualification,
                Some((*qualifying_minutes).max(1)),
                None,
                "PIT",
            );
            idx += 1;
            write_session(file, idx, "Race", SessionType::Race, Some(0), Some(*laps), "START");
            write_opponents(file, &q.opponents, *ai_level, q.ai_aggression);
        }
        Mode::Drift { start } => {
            write_session(file, 0, "Drift Session", SessionType::Drift, None, None, start.spawn_set());
        }
        Mode::Drag { matches, ai_level } => {
            let opp_slice = if q.opponents.len() > 1 {
                &q.opponents[..1]
            } else {
                &q.opponents[..]
            };
            let race = file.section_mut("RACE");
            race.set("CARS", opp_slice.len() + 1);
            race.set("AI_LEVEL", ai_level);
            write_session(file, 0, "Drag Race", SessionType::Drag, None, None, "START");
            file.section_mut("SESSION_0").set("MATCHES", (*matches).max(1));
            write_opponents(file, opp_slice, *ai_level, q.ai_aggression);
        }
    }

    let c = &q.conditions;
    let clamped_secs = if c.csp_24h {
        c.time_seconds.clamp(TIME_MIN_24H, TIME_MAX_24H)
    } else {
        c.time_seconds.clamp(TIME_MIN, TIME_MAX)
    };
    let secs = clamped_secs as f64;
    let temp = file.section_mut("TEMPERATURE");
    temp.set("AMBIENT", format!("{:.0}", c.ambient_c));
    temp.set(
        "ROAD",
        format!("{:.0}", road_temperature(secs, c.ambient_c, c.weather_temp_coeff)),
    );
    let lighting = file.section_mut("LIGHTING");
    lighting.set("SUN_ANGLE", format!("{:.2}", sun_angle(secs)));
    lighting.set("TIME_MULT", format!("{:.1}", c.time_multiplier));
    lighting.set("CLOUD_SPEED", "0.200");
    if let Some(ctrl) = c.weather_controller.as_deref().filter(|s| !s.is_empty()) {
        lighting.set("__CM_WEATHER_CONTROLLER", ctrl);
        lighting.set("__CM_WEATHER_TYPE", c.csp_weather_type.unwrap_or(15));
    } else if let Some(wtype) = c.csp_weather_type {
        lighting.set("__CM_WEATHER_TYPE", wtype);
    }
    file.section_mut("WEATHER").set("NAME", &c.weather_id);
    let wind = file.section_mut("WIND");
    wind.set("SPEED_KMH_MIN", 0);
    wind.set("SPEED_KMH_MAX", 0);
    wind.set("DIRECTION_DEG", 0);

    // "Optimum" track grip, CM's default preset.
    let dynamic = file.section_mut("DYNAMIC_TRACK");
    dynamic.set("SESSION_START", 100);
    dynamic.set("RANDOMNESS", 0);
    dynamic.set("LAP_GAIN", 1);
    dynamic.set("SESSION_TRANSFER", 100);
}
