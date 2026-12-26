//! Content health checks for installed Assetto Corsa cars and tracks.
//!
//! Detects missing or broken assets (physics data, 3D `.kn5` models referenced
//! by `lods.ini` / `models*.ini`, sound banks & GUIDs, track surfaces, AI
//! racing lines, cameras, minimaps, skins, and UI metadata).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::acd;
use crate::ini::IniFile;
use crate::json;

/// Impact level of a missing or broken content item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    /// Visual, AI, camera, LOD, or metadata gap; content may still load.
    Warning,
    /// Core file missing or corrupt; breaks loading, physics, geometry, or sound.
    Error,
}

impl Severity {
    pub fn label(self) -> &'static str {
        match self {
            Self::Error => "Critical",
            Self::Warning => "Warning",
        }
    }
}

/// One missing or broken asset detected inside a car or track folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub severity: Severity,
    /// Relative path or asset identifier (e.g. `data.acd`, `sfx/car.bank`, `ai/fast_lane.ai`).
    pub item: String,
    /// Short explanation of what breaks or degrades.
    pub detail: String,
}

/// Aggregated missing-item findings for a single car, track layout, or mod.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HealthReport {
    pub issues: Vec<Issue>,
}

impl HealthReport {
    pub fn is_ok(&self) -> bool {
        self.issues.is_empty()
    }

    pub fn has_errors(&self) -> bool {
        self.issues.iter().any(|i| i.severity == Severity::Error)
    }

    pub fn error_count(&self) -> usize {
        self.issues.iter().filter(|i| i.severity == Severity::Error).count()
    }

    pub fn warning_count(&self) -> usize {
        self.issues.iter().filter(|i| i.severity == Severity::Warning).count()
    }

    /// Compact label for card overlays and list badges.
    pub fn short_label(&self) -> Option<String> {
        let errs = self.error_count();
        let warns = self.warning_count();
        if errs > 0 {
            Some(format!("{errs} missing"))
        } else if warns > 0 {
            Some(format!("{warns} warn"))
        } else {
            None
        }
    }

    /// Detailed summary line for headers or breakdown cards.
    pub fn summary(&self) -> String {
        let errs = self.error_count();
        let warns = self.warning_count();
        match (errs, warns) {
            (0, 0) => "All checks passed".into(),
            (e, 0) => format!("{e} critical missing"),
            (0, w) => {
                if w == 1 {
                    "1 warning".into()
                } else {
                    format!("{w} warnings")
                }
            }
            (e, w) => format!("{e} critical · {w} warn"),
        }
    }

    /// Short comma-separated preview of missing items for compact list subtitles.
    pub fn missing_preview(&self, max_items: usize) -> Option<String> {
        if self.issues.is_empty() {
            return None;
        }
        let shown: Vec<&str> = self
            .issues
            .iter()
            .take(max_items)
            .map(|i| i.item.as_str())
            .collect();
        let extra = self.issues.len().saturating_sub(shown.len());
        if extra > 0 {
            Some(format!("Missing: {}, +{extra} more", shown.join(", ")))
        } else {
            Some(format!("Missing: {}", shown.join(", ")))
        }
    }

    /// Lowercased text of all issue items for search indexing.
    pub fn search_text(&self) -> String {
        if self.issues.is_empty() {
            return String::new();
        }
        let mut out = String::from("missing issues");
        if self.has_errors() {
            out.push_str(" broken critical error");
        }
        for issue in &self.issues {
            out.push(' ');
            out.push_str(&issue.item.to_lowercase());
        }
        out
    }

    fn push(&mut self, severity: Severity, item: impl Into<String>, detail: impl Into<String>) {
        self.issues.push(Issue {
            severity,
            item: item.into(),
            detail: detail.into(),
        });
    }

    fn finalize(&mut self) {
        // Critical errors first, preserving check order within the same severity.
        self.issues.sort_by_key(|a| std::cmp::Reverse(a.severity));
    }
}

/// Shared data loaded once per Assetto Corsa content scan.
#[derive(Debug, Default, Clone)]
pub struct ScanContext {
    /// Lowercased car/bank names registered in `<ac_root>/content/sfx/GUIDs.txt`.
    global_sound_banks: HashSet<String>,
    has_global_guids: bool,
}

impl ScanContext {
    /// Loads global Assetto Corsa indices (currently `content/sfx/GUIDs.txt`).
    pub fn load(ac_root: &Path) -> Self {
        let mut ctx = Self::default();
        let guids_path = ac_root.join("content").join("sfx").join("GUIDs.txt");
        if let Ok(text) = fs::read_to_string(&guids_path) {
            ctx.has_global_guids = true;
            for line in text.lines() {
                if let Some((_, rest)) = line.split_once("bank:/") {
                    let name = rest.trim().to_ascii_lowercase();
                    if !name.is_empty() {
                        ctx.global_sound_banks.insert(name);
                    }
                }
            }
        }
        ctx
    }

    fn has_global_bank(&self, car_id: &str) -> bool {
        self.global_sound_banks.contains(&car_id.to_ascii_lowercase())
    }
}

/// Case-insensitive directory listing cached for a single directory.
struct DirIndex {
    /// lowercased file name -> actual path
    files: HashMap<String, PathBuf>,
    /// lowercased directory name -> actual path
    dirs: HashMap<String, PathBuf>,
}

impl DirIndex {
    fn read(dir: &Path) -> Self {
        let mut files = HashMap::new();
        let mut dirs = HashMap::new();
        if let Ok(rd) = fs::read_dir(dir) {
            for entry in rd.flatten() {
                let path = entry.path();
                let Some(name) = entry.file_name().into_string().ok() else {
                    continue;
                };
                let key = name.to_ascii_lowercase();
                if path.is_dir() {
                    dirs.insert(key, path);
                } else if path.is_file() {
                    files.insert(key, path);
                }
            }
        }
        Self { files, dirs }
    }

    fn has_file(&self, name: &str) -> bool {
        self.files.contains_key(&name.to_ascii_lowercase())
    }

    fn file(&self, name: &str) -> Option<&Path> {
        self.files.get(&name.to_ascii_lowercase()).map(PathBuf::as_path)
    }

    fn dir(&self, name: &str) -> Option<&Path> {
        self.dirs.get(&name.to_ascii_lowercase()).map(PathBuf::as_path)
    }

    /// Resolves a relative path (possibly with subdirectories or backslashes) case-insensitively.
    fn resolve_file(&self, base_dir: &Path, rel: &str) -> bool {
        let norm = rel.trim().replace('\\', "/");
        if norm.is_empty() {
            return false;
        }
        if !norm.contains('/') {
            return self.has_file(&norm);
        }
        let mut cur = base_dir.to_path_buf();
        let parts: Vec<&str> = norm.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
        if parts.is_empty() {
            return false;
        }
        for (idx, part) in parts.iter().enumerate() {
            let is_last = idx + 1 == parts.len();
            let direct = cur.join(part);
            if is_last && direct.is_file() {
                return true;
            }
            if !is_last && direct.is_dir() {
                cur = direct;
                continue;
            }
            // Fallback to case-insensitive scan of `cur`.
            let found = fs::read_dir(&cur).ok().and_then(|rd| {
                rd.flatten().find_map(|e| {
                    let name = e.file_name().to_string_lossy().into_owned();
                    if name.eq_ignore_ascii_case(part) {
                        let p = e.path();
                        if (is_last && p.is_file()) || (!is_last && p.is_dir()) {
                            return Some(p);
                        }
                    }
                    None
                })
            });
            match found {
                Some(_) if is_last => return true,
                Some(p) => cur = p,
                None => return false,
            }
        }
        false
    }
}

/// Checks a single car folder for missing or broken assets.
pub fn check_car(dir: &Path, car_id: &str, ctx: &ScanContext) -> HealthReport {
    let mut report = HealthReport::default();
    let root = DirIndex::read(dir);

    // 1. Physics data (data.acd or data/) and lods.ini extraction
    let data_acd = root.file("data.acd");
    let data_dir = root.dir("data");
    let mut lods_text: Option<String> = None;

    match (data_acd, data_dir) {
        (None, None) => {
            report.push(
                Severity::Error,
                "data.acd / data/",
                "Missing physics data; car cannot load",
            );
        }
        (_, Some(dd)) => {
            let d_idx = DirIndex::read(dd);
            if data_acd.is_none() && !d_idx.has_file("car.ini") {
                report.push(
                    Severity::Error,
                    "data/car.ini",
                    "Unpacked data folder is missing car.ini",
                );
            }
            if let Some(lods_path) = d_idx.file("lods.ini") {
                lods_text = fs::read_to_string(lods_path).ok();
            }
            if lods_text.is_none()
                && let Some(acd_path) = data_acd
            {
                match acd::read_entry(acd_path, "lods.ini") {
                    Ok(Some(bytes)) => lods_text = Some(String::from_utf8_lossy(&bytes).into_owned()),
                    Ok(None) => {}
                    Err(_) => {
                        report.push(
                            Severity::Error,
                            "data.acd",
                            "Corrupt or unreadable data.acd archive",
                        );
                    }
                }
            }
        }
        (Some(acd_path), None) => match acd::read_entry(acd_path, "lods.ini") {
            Ok(Some(bytes)) => lods_text = Some(String::from_utf8_lossy(&bytes).into_owned()),
            Ok(None) => {}
            Err(_) => {
                report.push(
                    Severity::Error,
                    "data.acd",
                    "Corrupt or unreadable data.acd archive",
                );
            }
        },
    }

    // 2. 3D models (.kn5 via lods.ini, or fallback scan)
    let mut checked_lods = false;
    if let Some(text) = lods_text {
        let ini = IniFile::parse(&text);
        let mut seen = HashSet::new();
        for sec in ini.sections() {
            let upper = sec.name.to_ascii_uppercase();
            if !upper.starts_with("LOD_") {
                continue;
            }
            let Some(file) = sec
                .entries()
                .find(|(k, _)| k.eq_ignore_ascii_case("FILE"))
                .map(|(_, v)| v.trim())
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            checked_lods = true;
            if !seen.insert(file.to_ascii_lowercase()) {
                continue;
            }
            if !root.resolve_file(dir, file) {
                let is_primary = upper == "LOD_0";
                report.push(
                    if is_primary { Severity::Error } else { Severity::Warning },
                    file,
                    if is_primary {
                        "Missing primary 3D model referenced by lods.ini (LOD_0)".to_string()
                    } else {
                        format!("Missing LOD model referenced by lods.ini ({upper})")
                    },
                );
            }
        }
    }
    if !checked_lods {
        let has_any_kn5 = root
            .files
            .keys()
            .any(|k| k.ends_with(".kn5") && k != "collider.kn5");
        if !has_any_kn5 {
            report.push(
                Severity::Error,
                "*.kn5",
                "Missing 3D car model (.kn5)",
            );
        }
    }

    // 3. Collision mesh
    if !root.has_file("collider.kn5") {
        report.push(
            Severity::Warning,
            "collider.kn5",
            "Missing collision mesh",
        );
    }

    // 4. Sound bank & GUIDs.txt
    if let Some(sfx_dir) = root.dir("sfx") {
        let sfx = DirIndex::read(sfx_dir);
        let banks: Vec<&String> = sfx.files.keys().filter(|k| k.ends_with(".bank")).collect();
        let expected_bank = format!("{}.bank", car_id.to_ascii_lowercase());
        if banks.is_empty() {
            report.push(
                Severity::Error,
                format!("sfx/{car_id}.bank"),
                "Missing sound bank; car will have no audio or fail to load",
            );
        } else if !banks.iter().any(|b| **b == expected_bank) {
            report.push(
                Severity::Warning,
                format!("sfx/{car_id}.bank"),
                "No .bank file matches the car folder name",
            );
        }
        if ctx.has_global_guids && !ctx.has_global_bank(car_id) && !sfx.has_file("guids.txt") {
            report.push(
                Severity::Warning,
                "sfx/GUIDs.txt",
                "Missing sound GUIDs for mod car; engine audio may be silent",
            );
        }
    } else {
        report.push(
            Severity::Error,
            format!("sfx/{car_id}.bank"),
            "Missing sfx folder and sound bank",
        );
    }

    // 5. Skins & skin previews
    if let Some(skins_dir) = root.dir("skins") {
        let skins_idx = DirIndex::read(skins_dir);
        let skin_count = skins_idx.dirs.len();
        if skin_count == 0 {
            report.push(
                Severity::Error,
                "skins/",
                "No skin folders found",
            );
        } else {
            let mut missing_preview = 0usize;
            for skin_path in skins_idx.dirs.values() {
                let s_idx = DirIndex::read(skin_path);
                if !s_idx.has_file("preview.jpg") && !s_idx.has_file("preview.png") {
                    missing_preview += 1;
                }
            }
            if missing_preview > 0 {
                let detail = if missing_preview == skin_count {
                    if skin_count == 1 {
                        "Skin is missing preview.jpg".to_string()
                    } else {
                        format!("All {skin_count} skins are missing preview.jpg")
                    }
                } else {
                    format!("{missing_preview} of {skin_count} skins missing preview.jpg")
                };
                report.push(Severity::Warning, "skins/*/preview.jpg", detail);
            }
        }
    } else {
        report.push(
            Severity::Error,
            "skins/",
            "Missing skins folder",
        );
    }

    // 6. UI metadata & branding
    let ui_idx = root.dir("ui").map(DirIndex::read);
    match ui_idx.as_ref().and_then(|u| u.file("ui_car.json")) {
        None => {
            report.push(
                Severity::Warning,
                "ui/ui_car.json",
                "Missing car metadata (name, brand, specs)",
            );
        }
        Some(ui_json) => {
            if let Err(e) = json::parse_file(ui_json) {
                report.push(
                    Severity::Warning,
                    "ui/ui_car.json",
                    format!("Invalid JSON: {e}"),
                );
            }
        }
    }
    let has_badge = ui_idx.as_ref().is_some_and(|u| u.has_file("badge.png"));
    if !has_badge && !root.has_file("logo.png") {
        report.push(
            Severity::Warning,
            "ui/badge.png",
            "Missing brand badge and logo.png",
        );
    }

    report.finalize();
    report
}

/// Checks a single track layout (or single-layout track when `layout_id` is `None`).
pub fn check_track_layout(track_dir: &Path, track_id: &str, layout_id: Option<&str>) -> HealthReport {
    let mut report = HealthReport::default();
    let root = DirIndex::read(track_dir);

    let sub_dir = match layout_id {
        Some(l) => track_dir.join(l),
        None => track_dir.to_path_buf(),
    };
    let sub_exists = sub_dir.is_dir();
    let sub = if layout_id.is_some() {
        DirIndex::read(&sub_dir)
    } else {
        DirIndex::read(track_dir)
    };

    let ui_dir = match layout_id {
        Some(l) => track_dir.join("ui").join(l),
        None => track_dir.join("ui"),
    };
    let ui = DirIndex::read(&ui_dir);

    // 1. Track 3D models (models.ini / models_<layout>.ini or fallback <track_id>.kn5)
    let models_name = match layout_id {
        Some(l) => format!("models_{l}.ini"),
        None => "models.ini".to_string(),
    };
    if let Some(models_path) = root.file(&models_name) {
        if let Ok(text) = fs::read_to_string(models_path) {
            let ini = IniFile::parse(&text);
            let mut model_count = 0usize;
            let mut seen = HashSet::new();
            for sec in ini.sections() {
                let upper = sec.name.to_ascii_uppercase();
                // Only [MODEL_*] sections are required; [DYNAMIC_OBJECT_*] (balloons, birds)
                // are optional ambient objects that AC skips if absent.
                if !upper.starts_with("MODEL_") {
                    continue;
                }
                let Some(file) = sec
                    .entries()
                    .find(|(k, _)| k.eq_ignore_ascii_case("FILE"))
                    .map(|(_, v)| v.trim())
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                model_count += 1;
                if !seen.insert(file.to_ascii_lowercase()) {
                    continue;
                }
                if !root.resolve_file(track_dir, file) {
                    report.push(
                        Severity::Error,
                        file,
                        format!("Missing 3D model referenced by {models_name}"),
                    );
                }
            }
            if model_count == 0 {
                report.push(
                    Severity::Error,
                    models_name,
                    "No [MODEL_*] entries defined",
                );
            }
        } else {
            report.push(
                Severity::Error,
                models_name,
                "Unreadable models config file",
            );
        }
    } else {
        let fallback_kn5 = format!("{track_id}.kn5");
        if layout_id.is_some() || !root.has_file(&fallback_kn5) {
            let detail = if layout_id.is_some() {
                format!("Missing {models_name} for layout")
            } else {
                format!("Missing models.ini and {fallback_kn5}")
            };
            report.push(Severity::Error, models_name, detail);
        }
    }

    // 2. Layout folder & data/surfaces.ini + data/cameras.ini
    if !sub_exists {
        if let Some(l) = layout_id {
            report.push(
                Severity::Error,
                format!("{l}/"),
                "Missing layout data folder",
            );
        }
    } else {
        if let Some(data_dir) = sub.dir("data") {
            let data = DirIndex::read(data_dir);
            if !data.has_file("surfaces.ini") {
                report.push(
                    Severity::Error,
                    "data/surfaces.ini",
                    "Missing track surface physics",
                );
            }
            if !data.has_file("cameras.ini") {
                report.push(
                    Severity::Warning,
                    "data/cameras.ini",
                    "Missing trackside replay cameras",
                );
            }
        } else {
            report.push(
                Severity::Error,
                "data/surfaces.ini",
                "Missing layout data/ folder",
            );
        }

        // 3. AI racing line
        let has_fast_lane = sub
            .dir("ai")
            .is_some_and(|ai| DirIndex::read(ai).has_file("fast_lane.ai"));
        if !has_fast_lane {
            report.push(
                Severity::Warning,
                "ai/fast_lane.ai",
                "Missing AI racing line; AI opponents cannot drive",
            );
        }

        // 4. Minimap
        if !sub.has_file("map.png") {
            report.push(
                Severity::Warning,
                "map.png",
                "Missing track minimap image",
            );
        }
    }

    // 5. UI metadata and images
    match ui.file("ui_track.json") {
        None => {
            report.push(
                Severity::Warning,
                "ui/ui_track.json",
                "Missing track metadata",
            );
        }
        Some(ui_json) => {
            if let Err(e) = json::parse_file(ui_json) {
                report.push(
                    Severity::Warning,
                    "ui/ui_track.json",
                    format!("Invalid JSON: {e}"),
                );
            }
        }
    }
    if !ui.has_file("preview.png") {
        report.push(
            Severity::Warning,
            "ui/preview.png",
            "Missing track preview image",
        );
    }
    if !ui.has_file("outline.png") {
        report.push(
            Severity::Warning,
            "ui/outline.png",
            "Missing track outline image",
        );
    }

    report.finalize();
    report
}

/// Checks an entire track directory across all its layouts (used by Installed Mods).
pub fn check_track(track_dir: &Path, track_id: &str) -> HealthReport {
    let ui = track_dir.join("ui");
    let mut layout_ids: Vec<Option<String>> = Vec::new();
    if ui.join("ui_track.json").is_file() {
        layout_ids.push(None);
    }
    if let Ok(rd) = fs::read_dir(&ui) {
        let mut subs: Vec<String> = rd
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if p.is_dir() {
                    let name = e.file_name().to_string_lossy().into_owned();
                    if track_dir.join(&name).is_dir() || p.join("ui_track.json").is_file() {
                        return Some(name);
                    }
                }
                None
            })
            .collect();
        subs.sort();
        for s in subs {
            layout_ids.push(Some(s));
        }
    }
    if layout_ids.is_empty() {
        return check_track_layout(track_dir, track_id, None);
    }
    if layout_ids.len() == 1 {
        return check_track_layout(track_dir, track_id, layout_ids[0].as_deref());
    }

    // Multi-layout track: merge and deduplicate identical issues, prefixing layout-specific ones.
    let mut merged = HealthReport::default();
    let mut seen: HashSet<(Severity, String)> = HashSet::new();
    for lid in &layout_ids {
        let r = check_track_layout(track_dir, track_id, lid.as_deref());
        for issue in r.issues {
            let item = match lid {
                Some(l) => format!("{l}: {}", issue.item),
                None => issue.item,
            };
            if seen.insert((issue.severity, item.clone())) {
                merged.push(issue.severity, item, issue.detail);
            }
        }
    }
    merged.finalize();
    merged
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acd::AcdEntry;
    use crate::content::{scan_cars, scan_tracks};

    fn write_file(path: &Path, content: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    fn make_healthy_car(root: &Path, id: &str, packed: bool, global_guids: bool) -> PathBuf {
        let dir = root.join("content").join("cars").join(id);
        let lods = "[LOD_0]\nFILE=body.kn5\nIN=0\nOUT=50\n[LOD_1]\nFILE=body_lod_b.kn5\nIN=50\nOUT=200\n";
        if packed {
            fs::create_dir_all(&dir).unwrap();
            let entries = vec![
                AcdEntry { name: "car.ini".into(), data: b"[HEADER]\nVERSION=1\n".to_vec() },
                AcdEntry { name: "lods.ini".into(), data: lods.as_bytes().to_vec() },
            ];
            acd::write(&dir.join("data.acd"), &entries).unwrap();
        } else {
            write_file(&dir.join("data/car.ini"), b"[HEADER]\nVERSION=1\n");
            write_file(&dir.join("data/lods.ini"), lods.as_bytes());
        }
        write_file(&dir.join("body.kn5"), b"kn5");
        write_file(&dir.join("body_lod_b.kn5"), b"kn5");
        write_file(&dir.join("collider.kn5"), b"kn5");
        write_file(&dir.join(format!("sfx/{id}.bank")), b"bank");
        if global_guids {
            write_file(
                &root.join("content/sfx/GUIDs.txt"),
                format!("{{11111111-1111-1111-1111-111111111111}} bank:/{id}\n").as_bytes(),
            );
        } else {
            write_file(&dir.join("sfx/GUIDs.txt"), b"{2222} bank:/mod\n");
        }
        write_file(&dir.join("skins/red/preview.jpg"), b"jpg");
        write_file(&dir.join("ui/ui_car.json"), br#"{"name":"Test Car","brand":"Test"}"#);
        write_file(&dir.join("ui/badge.png"), b"png");
        dir
    }

    fn make_healthy_track(root: &Path, id: &str) -> PathBuf {
        let dir = root.join("content").join("tracks").join(id);
        write_file(
            &dir.join("models.ini"),
            b"[MODEL_0]\nFILE=main.kn5\n[DYNAMIC_OBJECT_0]\nFILE=missing_optional_balloon.kn5\n",
        );
        write_file(&dir.join("main.kn5"), b"kn5");
        write_file(&dir.join("data/surfaces.ini"), b"[SURFACE_0]\nKEY=ROAD\n");
        write_file(&dir.join("data/cameras.ini"), b"[HEADER]\nCAMERA_COUNT=1\n");
        write_file(&dir.join("ai/fast_lane.ai"), b"ai");
        write_file(&dir.join("map.png"), b"png");
        write_file(&dir.join("ui/ui_track.json"), br#"{"name":"Test Track","country":"Jordan"}"#);
        write_file(&dir.join("ui/preview.png"), b"png");
        write_file(&dir.join("ui/outline.png"), b"png");
        dir
    }

    #[test]
    fn healthy_unpacked_and_packed_cars_pass() {
        let tmp = tempfile::tempdir().unwrap();
        let unpacked = make_healthy_car(tmp.path(), "car_unpacked", false, true);
        let packed = make_healthy_car(tmp.path(), "car_packed", true, false);
        let ctx = ScanContext::load(tmp.path());

        let r1 = check_car(&unpacked, "car_unpacked", &ctx);
        assert!(r1.is_ok(), "unexpected issues: {:?}", r1.issues);

        let r2 = check_car(&packed, "car_packed", &ctx);
        assert!(r2.is_ok(), "unexpected issues: {:?}", r2.issues);
    }

    #[test]
    fn corrupt_data_acd_and_missing_lods_flagged() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = make_healthy_car(tmp.path(), "broken_car", false, false);
        fs::remove_dir_all(dir.join("data")).unwrap();
        write_file(&dir.join("data.acd"), b"not-a-valid-acd-file");
        let ctx = ScanContext::load(tmp.path());

        let r = check_car(&dir, "broken_car", &ctx);
        assert!(r.has_errors());
        assert!(
            r.issues
                .iter()
                .any(|i| i.severity == Severity::Error && i.item == "data.acd"),
            "expected corrupt data.acd error, got {:?}",
            r.issues
        );
    }

    #[test]
    fn car_missing_lod0_is_error_and_lod1_is_warning() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = make_healthy_car(tmp.path(), "lod_car", true, false);
        fs::remove_file(dir.join("body.kn5")).unwrap();
        fs::remove_file(dir.join("body_lod_b.kn5")).unwrap();
        fs::remove_file(dir.join("collider.kn5")).unwrap();
        let ctx = ScanContext::load(tmp.path());

        let r = check_car(&dir, "lod_car", &ctx);
        assert_eq!(r.error_count(), 1);
        assert_eq!(r.warning_count(), 2);
        assert_eq!(r.issues[0].severity, Severity::Error);
        assert_eq!(r.issues[0].item, "body.kn5");
        assert!(r.issues.iter().any(|i| i.severity == Severity::Warning && i.item == "body_lod_b.kn5"));
        assert!(r.issues.iter().any(|i| i.severity == Severity::Warning && i.item == "collider.kn5"));
    }

    #[test]
    fn mod_car_missing_guids_warns_when_not_in_global_guids() {
        let tmp = tempfile::tempdir().unwrap();
        let _stock = make_healthy_car(tmp.path(), "stock_car", false, true);
        let mod_dir = make_healthy_car(tmp.path(), "mod_car", false, false);
        fs::remove_file(mod_dir.join("sfx/GUIDs.txt")).unwrap();
        let ctx = ScanContext::load(tmp.path());

        let r = check_car(&mod_dir, "mod_car", &ctx);
        assert!(!r.has_errors());
        assert_eq!(r.warning_count(), 1);
        assert_eq!(r.issues[0].item, "sfx/GUIDs.txt");
    }

    #[test]
    fn track_ignores_dynamic_objects_and_flags_missing_models() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = make_healthy_track(tmp.path(), "good_track");
        let r = check_track_layout(&dir, "good_track", None);
        assert!(r.is_ok(), "unexpected issues: {:?}", r.issues);

        fs::remove_file(dir.join("main.kn5")).unwrap();
        fs::remove_file(dir.join("data/cameras.ini")).unwrap();
        let r2 = check_track_layout(&dir, "good_track", None);
        assert_eq!(r2.error_count(), 1);
        assert_eq!(r2.warning_count(), 1);
        assert_eq!(r2.issues[0].item, "main.kn5");
        assert_eq!(r2.issues[1].item, "data/cameras.ini");
    }

    #[test]
    fn multi_layout_track_merges_and_prefixes_issues() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("content/tracks/multi_track");
        write_file(&dir.join("models_gp.ini"), b"[MODEL_0]\nFILE=gp.kn5\n");
        write_file(&dir.join("gp.kn5"), b"kn5");
        write_file(&dir.join("gp/data/surfaces.ini"), b"[SURFACE_0]\n");
        write_file(&dir.join("gp/ai/fast_lane.ai"), b"ai");
        write_file(&dir.join("gp/map.png"), b"png");
        write_file(&dir.join("ui/gp/ui_track.json"), br#"{"name":"GP"}"#);
        write_file(&dir.join("ui/gp/preview.png"), b"png");
        write_file(&dir.join("ui/gp/outline.png"), b"png");

        write_file(&dir.join("models_drift.ini"), b"[MODEL_0]\nFILE=missing_drift.kn5\n");
        write_file(&dir.join("drift/data/surfaces.ini"), b"[SURFACE_0]\n");
        write_file(&dir.join("drift/data/cameras.ini"), b"[HEADER]\n");
        write_file(&dir.join("drift/ai/fast_lane.ai"), b"ai");
        write_file(&dir.join("drift/map.png"), b"png");
        write_file(&dir.join("ui/drift/ui_track.json"), br#"{"name":"Drift"}"#);
        write_file(&dir.join("ui/drift/preview.png"), b"png");
        write_file(&dir.join("ui/drift/outline.png"), b"png");

        let r = check_track(&dir, "multi_track");
        assert_eq!(r.error_count(), 1);
        assert_eq!(r.warning_count(), 1);
        assert_eq!(r.issues[0].item, "drift: missing_drift.kn5");
        assert_eq!(r.issues[1].item, "gp: data/cameras.ini");
    }

    #[test]
    fn content_scan_skips_empty_dlc_folders_but_keeps_broken_mods() {
        let tmp = tempfile::tempdir().unwrap();
        let _good = make_healthy_car(tmp.path(), "good_car", false, true);
        // Empty DLC placeholder folder should be skipped completely.
        fs::create_dir_all(tmp.path().join("content/cars/ks_unowned_dlc")).unwrap();
        // Partial broken mod car should still be loaded and flagged.
        write_file(
            &tmp.path().join("content/cars/partial_mod/ui/ui_car.json"),
            b"{invalid json",
        );

        let cars = scan_cars(tmp.path());
        assert_eq!(cars.len(), 2);
        assert!(!cars.iter().any(|c| c.id == "ks_unowned_dlc"));
        let broken = cars.iter().find(|c| c.id == "partial_mod").unwrap();
        assert!(broken.health.has_errors());
        assert!(broken.health.issues.iter().any(|i| i.item == "data.acd / data/"));

        // Empty track folder should also be skipped, while a partial track is kept.
        let _good_track = make_healthy_track(tmp.path(), "good_track");
        fs::create_dir_all(tmp.path().join("content/tracks/ks_empty_track")).unwrap();
        write_file(
            &tmp.path().join("content/tracks/partial_track/ui/ui_track.json"),
            br#"{"name":"Partial Track"}"#,
        );
        let tracks = scan_tracks(tmp.path());
        assert_eq!(tracks.len(), 2);
        assert!(!tracks.iter().any(|t| t.id == "ks_empty_track"));
        let broken_t = tracks.iter().find(|t| t.id == "partial_track").unwrap();
        assert!(broken_t.layouts[0].health.has_errors());
    }
}

