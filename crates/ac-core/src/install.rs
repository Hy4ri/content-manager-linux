//! Detecting and installing Assetto Corsa mod archives (zip, 7z, rar) and
//! standalone PP filter `.ini` files: cars, tracks, skins, PP filters,
//! Python/Lua apps, weather/Pure/Sol packages, and sound mods.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Car,
    Track,
    Skin,
    PpFilter,
    PythonApp,
    LuaApp,
    Weather,
    Sound,
}

impl Kind {
    /// Content subfolder under `<ac_root>/content/` for cars and tracks.
    pub fn folder(self) -> &'static str {
        match self {
            Kind::Car => "cars",
            Kind::Track => "tracks",
            Kind::Skin => "cars",
            Kind::Weather => "weather",
            Kind::Sound => "sfx",
            Kind::PpFilter => "ppfilters",
            Kind::PythonApp => "python",
            Kind::LuaApp => "lua",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Car => "Car",
            Kind::Track => "Track",
            Kind::Skin => "Skin",
            Kind::PpFilter => "PP Filter",
            Kind::PythonApp => "Python App",
            Kind::LuaApp => "Lua App",
            Kind::Weather => "Weather",
            Kind::Sound => "Sound",
        }
    }
}

/// How an archive item maps its entries onto disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtractMode {
    /// Extract everything under `prefix/` into `target/`.
    Directory,
    /// Extract recognized AC root subdirectories (`apps/`, `content/`, `extension/`,
    /// `system/`) under `prefix/` into `target` (`ac_root`), normalizing top-level
    /// casing for Linux filesystems.
    AcRootTree,
    /// Extract explicit `(archive_entry, destination_path)` file pairs.
    Files(Vec<(String, PathBuf)>),
    /// Copy the source file passed to `install()` directly to `target` (e.g. a
    /// standalone `.ini` PP filter dropped onto the window).
    CopySourceFile,
}

#[derive(Debug, Clone)]
pub struct Item {
    pub kind: Kind,
    pub id: String,
    /// Directory inside the archive (`""` for the archive root).
    pub prefix: String,
    pub target: PathBuf,
    pub exists: bool,
    pub mode: ExtractMode,
    /// Optional companion files outside `prefix` (e.g. Python app icons in `content/gui/icons`).
    pub extra_files: Vec<(String, PathBuf)>,
    /// Target car ID for car skins and car sound mods (`None` for non-car items or unresolved bare mods).
    pub target_car: Option<String>,
    /// True when the user must choose a target car before installing (bare skin or unmatched bare `.bank`).
    pub needs_car: bool,
    /// Short human-readable detail shown in the install preview (e.g. `"Car: abarth500"`, `"WeatherFX · Pure"`).
    pub detail: Option<String>,
}

impl Item {
    /// Assigns the target car for a bare skin or sound mod and recomputes `target`/`exists`.
    pub fn set_target_car(&mut self, ac_root: &Path, car_id: &str) -> Result<()> {
        validate_component(car_id)?;
        match self.kind {
            Kind::Skin => {
                validate_component(&self.id)?;
                let target = ac_root
                    .join("content")
                    .join("cars")
                    .join(car_id)
                    .join("skins")
                    .join(&self.id);
                self.exists = target.exists();
                self.target = target;
                self.target_car = Some(car_id.to_owned());
                self.needs_car = false;
                self.detail = Some(format!("Car: {car_id}"));
                Ok(())
            }
            Kind::Sound => {
                let target = ac_root.join("content").join("cars").join(car_id).join("sfx");
                if let ExtractMode::Files(pairs) = &mut self.mode {
                    let mut any_exists = false;
                    for (_, dst) in pairs.iter_mut() {
                        let file_name = dst
                            .file_name()
                            .context("sound file missing filename")?
                            .to_owned();
                        *dst = target.join(file_name);
                        if dst.exists() {
                            any_exists = true;
                        }
                    }
                    self.exists = any_exists;
                } else {
                    self.exists = target.exists();
                }
                self.target = target;
                self.target_car = Some(car_id.to_owned());
                self.needs_car = false;
                self.detail = Some(format!("Car sound · {car_id}"));
                Ok(())
            }
            _ => bail!("{} items do not take a target car", self.kind.label()),
        }
    }
}

fn parent(p: &str) -> &str {
    p.rsplit_once('/').map(|(a, _)| a).unwrap_or("")
}

fn last(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

fn strip_ext(name: &str) -> &str {
    name.rsplit_once('.').map(|(a, _)| a).unwrap_or(name)
}

fn is_ignored_entry(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    for seg in lower.split('/') {
        if seg == "__macosx"
            || seg == ".ds_store"
            || seg == "thumbs.db"
            || seg == "desktop.ini"
            || seg.starts_with("._")
        {
            return true;
        }
    }
    false
}

fn validate_component(id: &str) -> Result<()> {
    let mut components = Path::new(id).components();
    if !matches!(components.next(), Some(Component::Normal(_))) || components.next().is_some() {
        bail!("unsafe content identifier: {id}");
    }
    Ok(())
}

fn archive_name(name: &str) -> Result<String> {
    let mut name = name.replace('\\', "/");
    while let Some(stripped) = name.strip_prefix("./") {
        name = stripped.to_owned();
    }
    let trimmed = name.trim_end_matches('/').to_owned();
    if Path::new(&trimmed).components().any(|component| {
        matches!(
            component,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        bail!("unsafe archive path: {name}");
    }
    Ok(trimmed)
}

/// Checks whether a prefix `p` is equal to or nested inside `root`.
fn is_under(p: &str, root: &str) -> bool {
    if root.is_empty() {
        return true;
    }
    p == root || p.starts_with(&format!("{root}/"))
}

fn is_claimed(path: &str, claimed_prefixes: &[String]) -> bool {
    claimed_prefixes.iter().any(|root| is_under(path, root))
}

/// Case-insensitive lookup of an installed car folder in `<ac_root>/content/cars`.
fn installed_cars_map(ac_root: &Path) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let Ok(rd) = fs::read_dir(ac_root.join("content").join("cars")) else {
        return map;
    };
    for entry in rd.flatten() {
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            let name = entry.file_name().to_string_lossy().into_owned();
            map.insert(name.to_ascii_lowercase(), name);
        }
    }
    map
}

fn resolve_car_id(candidate: &str, installed_cars: &BTreeMap<String, String>) -> (String, bool) {
    if let Some(exact) = installed_cars.get(&candidate.to_ascii_lowercase()) {
        (exact.clone(), true)
    } else {
        (candidate.to_owned(), false)
    }
}

/// Normalizes leading standard AC folder names to lowercase so Windows-authored
/// archives merge cleanly into Linux AC directories.
fn normalize_ac_rel_path(rel: &str) -> Option<PathBuf> {
    const ALLOWED_TOP: [&str; 4] = ["apps", "content", "extension", "system"];
    let mut segs: Vec<&str> = rel.split('/').filter(|s| !s.is_empty()).collect();
    if segs.is_empty() {
        return None;
    }
    let top_lower = segs[0].to_ascii_lowercase();
    if !ALLOWED_TOP.contains(&top_lower.as_str()) {
        return None;
    }
    let mut out = PathBuf::from(&top_lower);
    // Normalize well-known 2nd/3rd level AC directories to lowercase.
    for (idx, seg) in segs.drain(1..).enumerate() {
        let low = seg.to_ascii_lowercase();
        let lower_it = match (top_lower.as_str(), idx) {
            ("apps", 0) => matches!(low.as_str(), "python" | "lua"),
            ("content", 0) => matches!(
                low.as_str(),
                "cars" | "tracks" | "weather" | "sfx" | "gui" | "textures" | "fonts" | "driver"
            ),
            ("content", 1) => matches!(low.as_str(), "icons"),
            ("system", 0) => matches!(low.as_str(), "cfg" | "shaders" | "data"),
            ("system", 1) => matches!(low.as_str(), "ppfilters"),
            ("system", 2) => matches!(
                low.as_str(),
                "pure_scripts" | "sol_custom_configs" | "csp_custom_configs"
            ),
            ("extension", 0) => matches!(
                low.as_str(),
                "weather"
                    | "weather-controllers"
                    | "config"
                    | "config-ext"
                    | "lua"
                    | "textures"
                    | "shaders"
                    | "sfx"
                    | "state"
            ),
            ("extension", 1) => matches!(low.as_str(), "tools" | "apps" | "pp-filters"),
            _ => false,
        };
        if lower_it {
            out.push(low);
        } else {
            out.push(seg);
        }
    }
    Some(out)
}

/// Heuristic for standalone `.ini` files that are AC post-processing filters.
pub fn looks_like_pp_filter(text: &str) -> bool {
    let mut sections = BTreeSet::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix('[')
            && let Some(end) = rest.find(']')
        {
            sections.insert(rest[..end].trim().to_ascii_uppercase());
        }
    }
    if sections.contains("YEBIS") || sections.contains("TONEMAPPING") {
        return true;
    }
    const MARKERS: [&str; 10] = [
        "AUTO_EXPOSURE",
        "COLOR",
        "GLARE",
        "DOF",
        "GODRAYS",
        "CHROMATIC_ABERRATION",
        "VIGNETTE",
        "OPTIMIZATIONS",
        "VARIOUS",
        "FEEDBACK",
    ];
    let hits = MARKERS.iter().filter(|m| sections.contains(**m)).count();
    hits >= 2
}

fn looks_like_ac_weather_ini(text: &str) -> bool {
    let upper = text.to_ascii_uppercase();
    (upper.contains("[CLOUDS]") || upper.contains("[LIGHTING]") || upper.contains("[FOG]"))
        && (upper.contains("COVER=") || upper.contains("SUN_PITCH_ANGLE=") || upper.contains("COLOR="))
}

fn looks_like_lua_app_manifest(text: &str) -> bool {
    let upper = text.to_ascii_uppercase();
    upper.contains("[ABOUT]") || upper.contains("[WINDOW_") || upper.contains("[CORE]")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Zip,
    SevenZ,
    Rar,
    PlainIni,
}

/// Sniffs the format from the file signature; extensions on downloads lie.
fn format(archive: &Path) -> Result<Format> {
    let mut magic = [0u8; 8];
    let mut file =
        File::open(archive).with_context(|| format!("cannot open {}", archive.display()))?;
    let n = file.read(&mut magic)?;
    let magic = &magic[..n];
    if magic.starts_with(b"PK\x03\x04") || magic.starts_with(b"PK\x05\x06") {
        Ok(Format::Zip)
    } else if magic.starts_with(b"7z\xBC\xAF\x27\x1C") {
        Ok(Format::SevenZ)
    } else if magic.starts_with(b"Rar!\x1A\x07") {
        Ok(Format::Rar)
    } else if archive
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ini"))
    {
        Ok(Format::PlainIni)
    } else {
        bail!("unsupported mod file (expected .zip, .7z, .rar or PP filter .ini)")
    }
}

fn open_7z(archive: &Path) -> Result<sevenz_rust2::ArchiveReader<File>> {
    sevenz_rust2::ArchiveReader::open(archive, sevenz_rust2::Password::empty())
        .context("cannot read 7z archive (password-protected archives are not supported)")
}

fn rar_name(header: &unrar::FileHeader) -> String {
    header.filename.to_string_lossy().into_owned()
}

/// RAR is the only backend that writes files itself, and it recreates links;
/// skip them so extraction never creates a symlink inside game content.
fn rar_is_link(header: &unrar::FileHeader) -> bool {
    const UNIX_TYPE: u32 = 0o170000;
    const UNIX_LINK: u32 = 0o120000;
    const WIN_REPARSE_POINT: u32 = 0x400;
    header.file_attr & UNIX_TYPE == UNIX_LINK || header.file_attr & WIN_REPARSE_POINT != 0
}

#[derive(Debug)]
struct ArchiveEntry {
    name: String,
    is_dir: bool,
}

fn list_entries(archive: &Path, fmt: Format) -> Result<Vec<ArchiveEntry>> {
    let mut out = Vec::new();
    match fmt {
        Format::Zip => {
            let mut zip = zip::ZipArchive::new(File::open(archive)?).context("not a zip archive")?;
            for i in 0..zip.len() {
                let f = zip.by_index(i)?;
                let is_dir = f.is_dir();
                let name = archive_name(f.name())?;
                if !name.is_empty() && !is_ignored_entry(&name) {
                    out.push(ArchiveEntry { name, is_dir });
                }
            }
        }
        Format::SevenZ => {
            let reader = open_7z(archive)?;
            for e in &reader.archive().files {
                if e.is_anti_item() {
                    continue;
                }
                let name = archive_name(e.name())?;
                if !name.is_empty() && !is_ignored_entry(&name) {
                    out.push(ArchiveEntry {
                        name,
                        is_dir: e.is_directory(),
                    });
                }
            }
        }
        Format::Rar => {
            let mut open = unrar::Archive::new(archive)
                .open_for_listing()
                .context("cannot read rar archive")?;
            while let Some(header) = open.read_header().context("cannot read rar archive")? {
                let entry = header.entry();
                if entry.is_encrypted() {
                    bail!("password-protected archives are not supported");
                }
                if !rar_is_link(entry) {
                    let name = archive_name(&rar_name(entry))?;
                    if !name.is_empty() && !is_ignored_entry(&name) {
                        out.push(ArchiveEntry {
                            name,
                            is_dir: entry.is_directory(),
                        });
                    }
                }
                open = header.skip()?;
            }
        }
        Format::PlainIni => {}
    }
    Ok(out)
}

/// Reads small text files (up to 32 KiB each) for content-sniffing bare `.ini` / `manifest.ini` files.
fn read_text_entries(
    archive: &Path,
    fmt: Format,
    wanted: &BTreeSet<String>,
) -> BTreeMap<String, String> {
    const MAX_PEEK: u64 = 32 * 1024;
    let mut out = BTreeMap::new();
    if wanted.is_empty() {
        return out;
    }
    match fmt {
        Format::Zip => {
            let Ok(file) = File::open(archive) else { return out };
            let Ok(mut zip) = zip::ZipArchive::new(file) else { return out };
            for i in 0..zip.len() {
                let Ok(f) = zip.by_index(i) else { continue };
                if f.is_dir() {
                    continue;
                }
                let Ok(name) = archive_name(f.name()) else { continue };
                if !wanted.contains(&name) {
                    continue;
                }
                let mut buf = Vec::new();
                if f.take(MAX_PEEK).read_to_end(&mut buf).is_ok() {
                    out.insert(name, String::from_utf8_lossy(&buf).into_owned());
                }
            }
        }
        Format::SevenZ => {
            let Ok(mut reader) = open_7z(archive) else { return out };
            let _ = reader.for_each_entries_with_decision(|entry, data| {
                if entry.is_directory() || entry.is_anti_item() {
                    return Ok(sevenz_rust2::EntryDecision::Continue);
                }
                if let Ok(name) = archive_name(entry.name())
                    && wanted.contains(&name)
                {
                    let mut buf = Vec::new();
                    if data.take(MAX_PEEK).read_to_end(&mut buf).is_ok() {
                        out.insert(name, String::from_utf8_lossy(&buf).into_owned());
                    }
                }
                Ok(sevenz_rust2::EntryDecision::Continue)
            });
        }
        Format::Rar => {
            let Ok(mut open) = unrar::Archive::new(archive).open_for_processing() else {
                return out;
            };
            while let Ok(Some(header)) = open.read_header() {
                let entry = header.entry();
                let name = archive_name(&rar_name(entry)).ok();
                if !entry.is_directory()
                    && !entry.is_encrypted()
                    && !rar_is_link(entry)
                    && let Some(name) = name.filter(|n| wanted.contains(n))
                {
                    match header.read() {
                        Ok((bytes, next)) => {
                            let slice = &bytes[..bytes.len().min(MAX_PEEK as usize)];
                            out.insert(name, String::from_utf8_lossy(slice).into_owned());
                            open = next;
                            continue;
                        }
                        Err(_) => break,
                    }
                }
                match header.skip() {
                    Ok(next) => open = next,
                    Err(_) => break,
                }
            }
        }
        Format::PlainIni => {}
    }
    out
}

/// Finds the path prefix immediately above a matching case-insensitive segment sequence,
/// e.g. `split_before_seq("MODS/Pure/extension/weather/pure/weather.lua", &["extension", "weather"])`
/// returns `Some(("MODS/Pure", "pure/weather.lua"))`.
fn split_at_seq<'a>(path: &'a str, seq: &[&str]) -> Option<(&'a str, &'a str)> {
    let segs: Vec<&str> = path.split('/').collect();
    if segs.len() < seq.len() {
        return None;
    }
    for i in 0..=segs.len() - seq.len() {
        if seq
            .iter()
            .enumerate()
            .all(|(j, target)| segs[i + j].eq_ignore_ascii_case(target))
        {
            let before_len: usize = segs[..i].iter().map(|s| s.len() + 1).sum();
            let prefix = if i == 0 {
                ""
            } else {
                &path[..before_len.saturating_sub(1)]
            };
            let after_start: usize = segs[..i + seq.len()].iter().map(|s| s.len() + 1).sum();
            let rest = if after_start >= path.len() {
                ""
            } else {
                &path[after_start..]
            };
            return Some((prefix, rest));
        }
    }
    None
}

fn first_segment(p: &str) -> &str {
    p.split('/').next().unwrap_or(p)
}

fn is_generic_wrapper(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "content"
            | "assettocorsa"
            | "assetto corsa"
            | "mods"
            | "mod"
            | "skin"
            | "skins"
            | "sfx"
            | "sound"
            | "sounds"
            | "cars"
            | "tracks"
            | "apps"
            | "python"
            | "lua"
            | "system"
            | "cfg"
            | "ppfilters"
            | "extension"
            | "weather"
    )
}

/// Inspects an archive (or standalone `.ini` PP filter) and plans what would be
/// installed under `ac_root`.
pub fn plan(archive: &Path, ac_root: &Path) -> Result<Vec<Item>> {
    let fmt = format(archive)?;
    let archive_stem = archive
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("mod");

    if fmt == Format::PlainIni {
        let bytes = fs::read(archive)
            .with_context(|| format!("reading {}", archive.display()))?;
        let text = String::from_utf8_lossy(&bytes);
        if !looks_like_pp_filter(&text) {
            bail!(
                "{} does not look like an Assetto Corsa PP filter",
                archive.display()
            );
        }
        let file_name = archive
            .file_name()
            .and_then(|s| s.to_str())
            .context("invalid filename")?;
        validate_component(file_name)?;
        let id = strip_ext(file_name).to_owned();
        let target = ac_root.join("system").join("cfg").join("ppfilters").join(file_name);
        return Ok(vec![Item {
            kind: Kind::PpFilter,
            id,
            prefix: String::new(),
            exists: target.exists(),
            target,
            mode: ExtractMode::CopySourceFile,
            extra_files: Vec::new(),
            target_car: None,
            needs_car: false,
            detail: Some("system/cfg/ppfilters".into()),
        }]);
    }

    let entries = list_entries(archive, fmt)?;
    let files: Vec<&str> = entries
        .iter()
        .filter(|e| !e.is_dir)
        .map(|e| e.name.as_str())
        .collect();
    if files.is_empty() {
        bail!("archive {} is empty", archive.display());
    }

    let installed_cars = installed_cars_map(ac_root);
    let mut items: Vec<Item> = Vec::new();
    let mut claimed: Vec<String> = Vec::new();

    // -------------------------------------------------------------------------
    // 1. Weather / Pure / Sol full AC-root packages (`extension/weather/...`
    //    or `extension/weather-controllers/...` alongside sibling AC root dirs).
    // -------------------------------------------------------------------------
    let mut wfx_roots: BTreeMap<String, (BTreeSet<String>, BTreeSet<String>)> = BTreeMap::new();
    for &f in &files {
        if let Some((ac_prefix, rest)) = split_at_seq(f, &["extension", "weather"]) {
            let impl_id = first_segment(rest);
            let file_low = last(f).to_ascii_lowercase();
            if !impl_id.is_empty()
                && (file_low == "weather.lua" || file_low == "manifest.ini")
                && rest.contains('/')
            {
                wfx_roots
                    .entry(ac_prefix.to_owned())
                    .or_default()
                    .0
                    .insert(impl_id.to_owned());
            }
        }
        if let Some((ac_prefix, rest)) = split_at_seq(f, &["extension", "weather-controllers"]) {
            let ctrl_id = first_segment(rest);
            let file_low = last(f).to_ascii_lowercase();
            if !ctrl_id.is_empty()
                && (file_low == "controller.lua" || file_low == "manifest.ini")
                && rest.contains('/')
            {
                wfx_roots
                    .entry(ac_prefix.to_owned())
                    .or_default()
                    .1
                    .insert(ctrl_id.to_owned());
            }
        }
    }

    for (ac_prefix, (impls, ctrls)) in &wfx_roots {
        // Count what AC top-level folders exist under this prefix.
        let mut has_apps_py = false;
        let mut has_apps_lua = false;
        let mut has_ppfilters = false;
        let mut has_ac_weather = false;
        let mut has_extra_ext = false;

        for &f in &files {
            let Some(rel) = (if ac_prefix.is_empty() {
                Some(f)
            } else {
                f.strip_prefix(ac_prefix).and_then(|r| r.strip_prefix('/'))
            }) else {
                continue;
            };
            let low = rel.to_ascii_lowercase();
            if low.starts_with("apps/python/") {
                has_apps_py = true;
            } else if low.starts_with("apps/lua/") {
                has_apps_lua = true;
            } else if low.starts_with("system/cfg/ppfilters/") {
                has_ppfilters = true;
            } else if low.starts_with("content/weather/") {
                has_ac_weather = true;
            } else if low.starts_with("extension/")
                && !low.starts_with("extension/weather/")
                && !low.starts_with("extension/weather-controllers/")
            {
                has_extra_ext = true;
            }
        }

        let is_full_package = has_apps_py
            || has_apps_lua
            || has_ppfilters
            || has_ac_weather
            || has_extra_ext
            || (!impls.is_empty() && !ctrls.is_empty())
            || impls.len() > 1
            || ctrls.len() > 1;

        if is_full_package {
            let id = if ac_prefix.is_empty() {
                archive_stem.to_owned()
            } else {
                last(ac_prefix).to_owned()
            };
            let mut parts = vec!["WeatherFX".to_string()];
            if has_apps_lua {
                parts.push("Lua apps".to_string());
            }
            if has_apps_py {
                parts.push("Python apps".to_string());
            }
            if has_ppfilters {
                parts.push("PP filters".to_string());
            }
            if has_ac_weather {
                parts.push("AC weather".to_string());
            }
            let exists = impls
                .iter()
                .any(|w| ac_root.join("extension").join("weather").join(w).exists())
                || ctrls.iter().any(|c| {
                    ac_root
                        .join("extension")
                        .join("weather-controllers")
                        .join(c)
                        .exists()
                });
            items.push(Item {
                kind: Kind::Weather,
                id,
                prefix: ac_prefix.clone(),
                target: ac_root.to_path_buf(),
                exists,
                mode: ExtractMode::AcRootTree,
                extra_files: Vec::new(),
                target_car: None,
                needs_car: false,
                detail: Some(parts.join(" · ")),
            });
            claimed.push(ac_prefix.clone());
        }
    }

    // -------------------------------------------------------------------------
    // 2. Cars & Tracks (existing logic, outermost wins).
    // -------------------------------------------------------------------------
    let mut ct_roots: BTreeSet<(Kind, String, String)> = BTreeSet::new();
    for &f in &files {
        if is_claimed(f, &claimed) {
            continue;
        }
        let lower = f.to_ascii_lowercase();
        let file = last(&lower);
        let dir = parent(f);
        let root = match file {
            "ui_car.json" if last(&dir.to_ascii_lowercase()) == "ui" => {
                Some((Kind::Car, parent(dir)))
            }
            "data.acd" => Some((Kind::Car, dir)),
            "ui_track.json" => {
                let d = dir.to_ascii_lowercase();
                if last(&d) == "ui" {
                    Some((Kind::Track, parent(dir)))
                } else if last(parent(&d)) == "ui" {
                    Some((Kind::Track, parent(parent(dir))))
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some((kind, prefix)) = root {
            let id = if prefix.is_empty() {
                archive_stem
            } else {
                last(prefix)
            };
            ct_roots.insert((kind, id.to_owned(), prefix.to_owned()));
        }
    }
    let all_ct: Vec<_> = ct_roots.iter().cloned().collect();
    ct_roots.retain(|(_, _, p)| {
        !all_ct.iter().any(|(_, _, other)| {
            other != p && !other.is_empty() && p.starts_with(&format!("{other}/"))
        })
    });
    for (kind, id, prefix) in ct_roots {
        validate_component(&id)?;
        let target = ac_root.join("content").join(kind.folder()).join(&id);
        items.push(Item {
            kind,
            id,
            prefix: prefix.clone(),
            exists: target.exists(),
            target,
            mode: ExtractMode::Directory,
            extra_files: Vec::new(),
            target_car: None,
            needs_car: false,
            detail: None,
        });
        claimed.push(prefix);
    }

    // -------------------------------------------------------------------------
    // 3. Standalone WeatherFX implementations, controllers, and classic AC weather.
    // -------------------------------------------------------------------------
    let mut weather_roots: BTreeMap<String, (String, PathBuf, &'static str)> = BTreeMap::new();
    let mut bare_weather_inis: BTreeSet<String> = BTreeSet::new();
    let mut bare_manifests: BTreeSet<String> = BTreeSet::new();

    for &f in &files {
        if is_claimed(f, &claimed) {
            continue;
        }
        let file_low = last(f).to_ascii_lowercase();
        let dir = parent(f);
        if let Some((_, rest)) = split_at_seq(f, &["extension", "weather"]) {
            let impl_id = first_segment(rest);
            if !impl_id.is_empty() && (file_low == "weather.lua" || file_low == "manifest.ini") {
                let cut = f.len() - rest.len() + impl_id.len();
                let prefix = f[..cut].to_owned();
                weather_roots.entry(prefix).or_insert_with(|| {
                    (
                        impl_id.to_owned(),
                        ac_root.join("extension").join("weather").join(impl_id),
                        "WeatherFX implementation",
                    )
                });
                continue;
            }
        }
        if let Some((_, rest)) = split_at_seq(f, &["extension", "weather-controllers"]) {
            let ctrl_id = first_segment(rest);
            if !ctrl_id.is_empty() && (file_low == "controller.lua" || file_low == "manifest.ini") {
                let cut = f.len() - rest.len() + ctrl_id.len();
                let prefix = f[..cut].to_owned();
                weather_roots.entry(prefix).or_insert_with(|| {
                    (
                        ctrl_id.to_owned(),
                        ac_root
                            .join("extension")
                            .join("weather-controllers")
                            .join(ctrl_id),
                        "WeatherFX controller",
                    )
                });
                continue;
            }
        }
        if let Some((_, rest)) = split_at_seq(f, &["content", "weather"]) {
            let w_id = first_segment(rest);
            if !w_id.is_empty() && file_low == "weather.ini" {
                let prefix = dir;
                weather_roots.entry(prefix.to_owned()).or_insert_with(|| {
                    (
                        w_id.to_owned(),
                        ac_root.join("content").join("weather").join(w_id),
                        "AC weather",
                    )
                });
                continue;
            }
        }
        if file_low == "weather.lua" {
            let has_manifest = files.iter().any(|o| {
                parent(o) == dir && last(o).eq_ignore_ascii_case("manifest.ini")
            });
            if has_manifest {
                let id = if dir.is_empty() { archive_stem } else { last(dir) };
                weather_roots.entry(dir.to_owned()).or_insert_with(|| {
                    (
                        id.to_owned(),
                        ac_root.join("extension").join("weather").join(id),
                        "WeatherFX implementation",
                    )
                });
            }
        } else if file_low == "controller.lua" {
            let has_manifest = files.iter().any(|o| {
                parent(o) == dir && last(o).eq_ignore_ascii_case("manifest.ini")
            });
            if has_manifest {
                let id = if dir.is_empty() { archive_stem } else { last(dir) };
                weather_roots.entry(dir.to_owned()).or_insert_with(|| {
                    (
                        id.to_owned(),
                        ac_root
                            .join("extension")
                            .join("weather-controllers")
                            .join(id),
                        "WeatherFX controller",
                    )
                });
            }
        } else if file_low == "weather.ini" {
            let has_curves = files.iter().any(|o| {
                parent(o) == dir && last(o).eq_ignore_ascii_case("colorcurves.ini")
            });
            if has_curves {
                let id = if dir.is_empty() { archive_stem } else { last(dir) };
                weather_roots.entry(dir.to_owned()).or_insert_with(|| {
                    (
                        id.to_owned(),
                        ac_root.join("content").join("weather").join(id),
                        "AC weather",
                    )
                });
            } else {
                bare_weather_inis.insert(f.to_owned());
            }
        } else if file_low == "manifest.ini" {
            bare_manifests.insert(f.to_owned());
        }
    }

    // Collect candidate bare `.ini` files that could be PP filters so we only scan
    // the archive once for all content peeks.
    let mut bare_pp_candidates: BTreeSet<String> = BTreeSet::new();
    for &f in &files {
        if is_claimed(f, &claimed) {
            continue;
        }
        let low = last(f).to_ascii_lowercase();
        if low.ends_with(".ini")
            && !matches!(
                low.as_str(),
                "manifest.ini"
                    | "skin.ini"
                    | "weather.ini"
                    | "colorcurves.ini"
                    | "ext_config.ini"
                    | "settings.ini"
                    | "python.ini"
                    | "data.ini"
                    | "desktop.ini"
            )
            && split_at_seq(f, &["ppfilters"]).is_none()
            && split_at_seq(f, &["apps", "python"]).is_none()
            && split_at_seq(f, &["apps", "lua"]).is_none()
            && split_at_seq(f, &["extension"]).is_none()
        {
            bare_pp_candidates.insert(f.to_owned());
        }
    }

    let mut peek_wanted = BTreeSet::new();
    peek_wanted.extend(bare_weather_inis.iter().cloned());
    peek_wanted.extend(bare_manifests.iter().cloned());
    peek_wanted.extend(bare_pp_candidates.iter().cloned());
    let peeked = read_text_entries(archive, fmt, &peek_wanted);

    for f in &bare_weather_inis {
        if let Some(txt) = peeked.get(f)
            && looks_like_ac_weather_ini(txt)
        {
            let dir = parent(f);
            let id = if dir.is_empty() { archive_stem } else { last(dir) };
            weather_roots.entry(dir.to_owned()).or_insert_with(|| {
                (
                    id.to_owned(),
                    ac_root.join("content").join("weather").join(id),
                    "AC weather",
                )
            });
        }
    }

    for (prefix, (id, target, desc)) in weather_roots {
        if is_claimed(&prefix, &claimed) {
            continue;
        }
        validate_component(&id)?;
        items.push(Item {
            kind: Kind::Weather,
            id,
            prefix: prefix.clone(),
            exists: target.exists(),
            target,
            mode: ExtractMode::Directory,
            extra_files: Vec::new(),
            target_car: None,
            needs_car: false,
            detail: Some(desc.into()),
        });
        claimed.push(prefix);
    }

    // -------------------------------------------------------------------------
    // 4. Python Apps (`apps/python/<AppName>`, `python/<AppName>/<AppName>.py`,
    //    or bare `<AppName>/<AppName>.py`).
    // -------------------------------------------------------------------------
    let mut py_roots: BTreeMap<String, String> = BTreeMap::new();
    for &f in &files {
        if is_claimed(f, &claimed) {
            continue;
        }
        if let Some((_, rest)) = split_at_seq(f, &["apps", "python"]) {
            let app_id = first_segment(rest);
            if !app_id.is_empty()
                && rest.contains('/')
                && !app_id.eq_ignore_ascii_case("system")
                && !app_id.eq_ignore_ascii_case("__pycache__")
            {
                let cut = f.len() - rest.len() + app_id.len();
                let prefix = f[..cut].to_owned();
                py_roots.entry(prefix).or_insert_with(|| app_id.to_owned());
                continue;
            }
        }
        let file = last(f);
        if file
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("py"))
        {
            let dir = parent(f);
            let stem = strip_ext(file);
            let folder = last(dir);
            if !dir.is_empty()
                && folder.eq_ignore_ascii_case(stem)
                && !folder.eq_ignore_ascii_case("system")
                && !folder.eq_ignore_ascii_case("__pycache__")
                && split_at_seq(f, &["apps", "lua"]).is_none()
                && split_at_seq(f, &["extension"]).is_none()
            {
                py_roots
                    .entry(dir.to_owned())
                    .or_insert_with(|| folder.to_owned());
            }
        }
    }

    // Collect companion taskbar icons in `content/gui/icons/` if present.
    let gui_icons: Vec<(&str, &str)> = files
        .iter()
        .filter(|&&f| !is_claimed(f, &claimed))
        .filter_map(|&f| {
            let (_, rest) = split_at_seq(f, &["content", "gui", "icons"])?;
            (!rest.is_empty() && !rest.contains('/')).then_some((f, rest))
        })
        .collect();

    let single_py_app = py_roots.len() == 1;
    for (prefix, app_id) in py_roots {
        if is_claimed(&prefix, &claimed) {
            continue;
        }
        validate_component(&app_id)?;
        let target = ac_root.join("apps").join("python").join(&app_id);
        let id_low = app_id.to_ascii_lowercase();
        let mut extra_files = Vec::new();
        for &(icon_entry, icon_name) in &gui_icons {
            let icon_low = icon_name.to_ascii_lowercase();
            if single_py_app || icon_low.starts_with(&id_low) {
                extra_files.push((
                    icon_entry.to_owned(),
                    ac_root
                        .join("content")
                        .join("gui")
                        .join("icons")
                        .join(icon_name),
                ));
            }
        }
        items.push(Item {
            kind: Kind::PythonApp,
            id: app_id,
            prefix: prefix.clone(),
            exists: target.exists(),
            target,
            mode: ExtractMode::Directory,
            extra_files,
            target_car: None,
            needs_car: false,
            detail: Some("apps/python".into()),
        });
        claimed.push(prefix);
    }

    // -------------------------------------------------------------------------
    // 5. Lua Apps (`apps/lua/<App>`, `extension/lua/tools/<Tool>`, or bare
    //    `<App>/manifest.ini` + `.lua`).
    // -------------------------------------------------------------------------
    let mut lua_roots: BTreeMap<String, (String, PathBuf, &'static str)> = BTreeMap::new();
    for &f in &files {
        if is_claimed(f, &claimed) {
            continue;
        }
        if let Some((_, rest)) = split_at_seq(f, &["apps", "lua"]) {
            let app_id = first_segment(rest);
            if !app_id.is_empty() && rest.contains('/') {
                let cut = f.len() - rest.len() + app_id.len();
                let prefix = f[..cut].to_owned();
                lua_roots.entry(prefix).or_insert_with(|| {
                    (
                        app_id.to_owned(),
                        ac_root.join("apps").join("lua").join(app_id),
                        "apps/lua",
                    )
                });
                continue;
            }
        }
        if let Some((_, rest)) = split_at_seq(f, &["extension", "lua", "tools"]) {
            let tool_id = first_segment(rest);
            if !tool_id.is_empty() && rest.contains('/') {
                let cut = f.len() - rest.len() + tool_id.len();
                let prefix = f[..cut].to_owned();
                lua_roots.entry(prefix).or_insert_with(|| {
                    (
                        tool_id.to_owned(),
                        ac_root
                            .join("extension")
                            .join("lua")
                            .join("tools")
                            .join(tool_id),
                        "CSP Lua tool",
                    )
                });
                continue;
            }
        }
    }
    for f in &bare_manifests {
        if is_claimed(f, &claimed) {
            continue;
        }
        let dir = parent(f);
        if lua_roots.contains_key(dir) {
            continue;
        }
        let has_lua = files.iter().any(|&o| {
            parent(o) == dir
                && last(o)
                    .rsplit_once('.')
                    .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("lua"))
                && !last(o).eq_ignore_ascii_case("weather.lua")
                && !last(o).eq_ignore_ascii_case("controller.lua")
        });
        if has_lua
            && peeked
                .get(f)
                .is_some_and(|txt| looks_like_lua_app_manifest(txt))
        {
            let app_id = if dir.is_empty() { archive_stem } else { last(dir) };
            lua_roots.entry(dir.to_owned()).or_insert_with(|| {
                (
                    app_id.to_owned(),
                    ac_root.join("apps").join("lua").join(app_id),
                    "apps/lua",
                )
            });
        }
    }
    for (prefix, (app_id, target, desc)) in lua_roots {
        if is_claimed(&prefix, &claimed) {
            continue;
        }
        validate_component(&app_id)?;
        items.push(Item {
            kind: Kind::LuaApp,
            id: app_id,
            prefix: prefix.clone(),
            exists: target.exists(),
            target,
            mode: ExtractMode::Directory,
            extra_files: Vec::new(),
            target_car: None,
            needs_car: false,
            detail: Some(desc.into()),
        });
        claimed.push(prefix);
    }

    // -------------------------------------------------------------------------
    // 6. Skins (`content/cars/<car>/skins/<skin>`, `cars/<car>/skins/<skin>`,
    //    `<car>/skins/<skin>`, or bare `<skin>/ui_skin.json`).
    // -------------------------------------------------------------------------
    let mut skin_roots: BTreeMap<String, (String, Option<(String, bool)>)> = BTreeMap::new();
    for &f in &files {
        if is_claimed(f, &claimed) {
            continue;
        }
        let file_low = last(f).to_ascii_lowercase();
        let dir = parent(f);

        // Pattern A: `.../skins/<skin_id>/<file>`
        if let Some((before_skins, rest)) = split_at_seq(f, &["skins"]) {
            let skin_id = first_segment(rest);
            if !skin_id.is_empty()
                && rest.contains('/')
                && (matches!(
                    file_low.as_str(),
                    "ui_skin.json" | "skin.ini" | "livery.png" | "preview.jpg" | "preview.png"
                ) || file_low.ends_with(".dds"))
            {
                let cut = f.len() - rest.len() + skin_id.len();
                let prefix = f[..cut].to_owned();
                let car_info = resolve_skin_car(before_skins, &installed_cars);
                skin_roots
                    .entry(prefix)
                    .or_insert_with(|| (skin_id.to_owned(), car_info));
                continue;
            }
        }

        // Pattern B: bare `ui_skin.json`, or `skin.ini` with livery/preview/dds in same dir
        let is_bare_skin_marker = file_low == "ui_skin.json"
            || (file_low == "skin.ini"
                && files.iter().any(|&o| {
                    parent(o) == dir
                        && matches!(
                            last(o).to_ascii_lowercase().as_str(),
                            "livery.png" | "preview.jpg" | "preview.png"
                        )
                }));
        if is_bare_skin_marker {
            let skin_id = if dir.is_empty() { archive_stem } else { last(dir) };
            skin_roots
                .entry(dir.to_owned())
                .or_insert_with(|| (skin_id.to_owned(), None));
        }
    }
    for (prefix, (skin_id, car_info)) in skin_roots {
        if is_claimed(&prefix, &claimed) {
            continue;
        }
        validate_component(&skin_id)?;
        let (target, target_car, needs_car, detail) = match car_info {
            Some((car_id, installed)) => {
                validate_component(&car_id)?;
                let t = ac_root
                    .join("content")
                    .join("cars")
                    .join(&car_id)
                    .join("skins")
                    .join(&skin_id);
                let d = if installed {
                    format!("Car: {car_id}")
                } else {
                    format!("Car: {car_id} (not installed)")
                };
                (t, Some(car_id), false, Some(d))
            }
            None => (
                PathBuf::new(),
                None,
                true,
                Some("Select target car before installing".into()),
            ),
        };
        items.push(Item {
            kind: Kind::Skin,
            id: skin_id,
            prefix: prefix.clone(),
            exists: !needs_car && target.exists(),
            target,
            mode: ExtractMode::Directory,
            extra_files: Vec::new(),
            target_car,
            needs_car,
            detail,
        });
        claimed.push(prefix);
    }

    // -------------------------------------------------------------------------
    // 7. PP Filters (`.../ppfilters/<name>.ini` + companion Pure/Sol/CSP scripts,
    //    or content-sniffed bare `.ini` PP filters).
    // -------------------------------------------------------------------------
    let pp_dir_target = ac_root.join("system").join("cfg").join("ppfilters");
    let mut pp_inis: Vec<(String, String, String)> = Vec::new(); // (archive_entry, ppfilters_dir, filter_name)

    for &f in &files {
        if is_claimed(f, &claimed) {
            continue;
        }
        if let Some((_, rest)) = split_at_seq(f, &["ppfilters"])
            && !rest.contains('/')
            && rest
                .rsplit_once('.')
                .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("ini"))
        {
            let name = strip_ext(rest).to_owned();
            pp_inis.push((f.to_owned(), parent(f).to_owned(), name));
        }
    }
    for f in &bare_pp_candidates {
        if is_claimed(f, &claimed) {
            continue;
        }
        if peeked
            .get(f)
            .is_some_and(|txt| looks_like_pp_filter(txt))
        {
            let name = strip_ext(last(f)).to_owned();
            pp_inis.push((f.clone(), parent(f).to_owned(), name));
        }
    }

    const COMPANION_DIRS: [&str; 3] = ["pure_scripts", "sol_custom_configs", "csp_custom_configs"];
    for (entry, pp_dir, filter_name) in &pp_inis {
        let file_name = last(entry);
        validate_component(file_name)?;
        let dst_ini = pp_dir_target.join(file_name);
        let mut pairs = vec![(entry.clone(), dst_ini.clone())];
        let filter_low = filter_name.to_ascii_lowercase();
        let single_in_dir = pp_inis.iter().filter(|(_, d, _)| d == pp_dir).count() == 1;

        for &other in &files {
            if is_claimed(other, &claimed) || other == entry {
                continue;
            }
            for &sub in &COMPANION_DIRS {
                if let Some((before, rest)) = split_at_seq(other, &[sub]) {
                    if rest.is_empty() {
                        continue;
                    }
                    // Must sit under the same `pp_dir` (or be at root if bare filter).
                    let same_scope = before == pp_dir || (pp_dir.is_empty() && before.is_empty());
                    if !same_scope {
                        continue;
                    }
                    let first = first_segment(rest);
                    let first_stem = strip_ext(first).to_ascii_lowercase();
                    if first_stem == filter_low || single_in_dir {
                        let dst = pp_dir_target.join(sub).join(rest);
                        pairs.push((other.to_owned(), dst));
                    }
                }
            }
        }

        let detail = if pairs.len() > 1 {
            format!("system/cfg/ppfilters (+{} script files)", pairs.len() - 1)
        } else {
            "system/cfg/ppfilters".to_string()
        };
        items.push(Item {
            kind: Kind::PpFilter,
            id: filter_name.clone(),
            prefix: entry.clone(),
            exists: dst_ini.exists(),
            target: dst_ini,
            mode: ExtractMode::Files(pairs),
            extra_files: Vec::new(),
            target_car: None,
            needs_car: false,
            detail: Some(detail),
        });
    }

    // -------------------------------------------------------------------------
    // 8. Sound Mods (`content/cars/<car>/sfx/*.bank`, `content/sfx/*.bank`,
    //    or bare `sfx/<car>.bank` / `<car>.bank` + `GUIDs.txt`).
    // -------------------------------------------------------------------------
    let mut sound_dirs: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for &f in &files {
        if is_claimed(f, &claimed) {
            continue;
        }
        let low = last(f).to_ascii_lowercase();
        if low.ends_with(".bank")
            || (split_at_seq(f, &["content", "sfx"]).is_some()
                && (low == "guids.txt" || low.ends_with(".wav") || low.ends_with(".mp3")))
        {
            sound_dirs.entry(parent(f).to_owned()).or_default().push(f);
        }
    }

    for (dir, bank_files) in sound_dirs {
        if is_claimed(&dir, &claimed) {
            continue;
        }
        // Gather all audio files in this dir (`.bank`, `GUIDs.txt`, `.wav`, `.mp3`).
        let dir_audio: Vec<&str> = files
            .iter()
            .copied()
            .filter(|&f| {
                parent(f) == dir && {
                    let low = last(f).to_ascii_lowercase();
                    low.ends_with(".bank")
                        || low == "guids.txt"
                        || low.ends_with(".wav")
                        || low.ends_with(".mp3")
                }
            })
            .collect();

        // Pattern A: global `content/sfx/...`
        let sample = bank_files[0];
        let is_global_path = split_at_seq(sample, &["content", "sfx"]).is_some();
        let primary_bank = bank_files
            .iter()
            .copied()
            .find(|f| {
                let low = last(f).to_ascii_lowercase();
                low.ends_with(".bank") && !low.ends_with(".strings.bank")
            })
            .unwrap_or(sample);
        let bank_stem = strip_ext(last(primary_bank));
        let is_global_bank = bank_stem.eq_ignore_ascii_case("common")
            || bank_stem.eq_ignore_ascii_case("common.strings");

        if is_global_path || is_global_bank {
            let target = ac_root.join("content").join("sfx");
            let pairs: Vec<(String, PathBuf)> = dir_audio
                .iter()
                .map(|&f| (f.to_owned(), target.join(last(f))))
                .collect();
            let exists = pairs.iter().any(|(_, dst)| dst.exists());
            items.push(Item {
                kind: Kind::Sound,
                id: bank_stem.to_owned(),
                prefix: dir.clone(),
                exists,
                target,
                mode: ExtractMode::Files(pairs),
                extra_files: Vec::new(),
                target_car: None,
                needs_car: false,
                detail: Some("Global AC audio (content/sfx)".into()),
            });
            claimed.push(dir);
            continue;
        }

        // Pattern B: car path `.../cars/<car_id>/sfx` or `<installed_car>/sfx`
        let car_info = if let Some((before_sfx, _)) = split_at_seq(sample, &["sfx"]) {
            resolve_sound_car(before_sfx, bank_stem, &installed_cars)
        } else {
            // Bare `<car_id>.bank` at root or random folder: match stem against installed cars.
            let (resolved, found) = resolve_car_id(bank_stem, &installed_cars);
            found.then_some((resolved, true))
        };

        let (target, target_car, needs_car, detail, pairs, exists) = match car_info {
            Some((car_id, installed)) => {
                validate_component(&car_id)?;
                let sfx_dir = ac_root.join("content").join("cars").join(&car_id).join("sfx");
                let pairs: Vec<(String, PathBuf)> = dir_audio
                    .iter()
                    .map(|&f| (f.to_owned(), sfx_dir.join(last(f))))
                    .collect();
                let exists = pairs.iter().any(|(_, dst)| dst.exists());
                let detail = if installed {
                    format!("Car sound · {car_id}")
                } else {
                    format!("Car sound · {car_id} (not installed)")
                };
                (sfx_dir, Some(car_id), false, detail, pairs, exists)
            }
            None => {
                let pairs: Vec<(String, PathBuf)> = dir_audio
                    .iter()
                    .map(|&f| (f.to_owned(), PathBuf::from(last(f))))
                    .collect();
                (
                    PathBuf::new(),
                    None,
                    true,
                    "Select target car before installing".to_string(),
                    pairs,
                    false,
                )
            }
        };

        let id = target_car
            .clone()
            .unwrap_or_else(|| bank_stem.to_owned());
        validate_component(&id)?;
        items.push(Item {
            kind: Kind::Sound,
            id,
            prefix: dir.clone(),
            exists,
            target,
            mode: ExtractMode::Files(pairs),
            extra_files: Vec::new(),
            target_car,
            needs_car,
            detail: Some(detail),
        });
        claimed.push(dir);
    }

    if items.is_empty() {
        bail!(
            "no Assetto Corsa mods found in {} (checked cars, tracks, skins, PP filters, Python/Lua apps, weather/Pure/Sol, and sounds)",
            archive.display()
        );
    }
    Ok(items)
}

fn resolve_skin_car(
    before_skins: &str,
    installed_cars: &BTreeMap<String, String>,
) -> Option<(String, bool)> {
    if before_skins.is_empty() {
        return None;
    }
    let candidate = last(before_skins);
    if candidate.is_empty() || is_generic_wrapper(candidate) {
        return None;
    }
    let parent_seg = last(parent(before_skins));
    // Explicit `.../cars/<car_id>/skins/...` always identifies `<car_id>`.
    if parent_seg.eq_ignore_ascii_case("cars") {
        return Some(resolve_car_id(candidate, installed_cars));
    }
    // Otherwise only auto-bind if `<candidate>` matches an installed car folder.
    let (resolved, installed) = resolve_car_id(candidate, installed_cars);
    installed.then_some((resolved, true))
}

fn resolve_sound_car(
    before_sfx: &str,
    bank_stem: &str,
    installed_cars: &BTreeMap<String, String>,
) -> Option<(String, bool)> {
    if !before_sfx.is_empty() {
        let candidate = last(before_sfx);
        if !candidate.is_empty() && !is_generic_wrapper(candidate) {
            let parent_seg = last(parent(before_sfx));
            if parent_seg.eq_ignore_ascii_case("cars") {
                return Some(resolve_car_id(candidate, installed_cars));
            }
            let (resolved, installed) = resolve_car_id(candidate, installed_cars);
            if installed {
                return Some((resolved, true));
            }
        }
    }
    // Fallback: match `<bank_stem>.bank` against installed cars.
    let (resolved, installed) = resolve_car_id(bank_stem, installed_cars);
    installed.then_some((resolved, true))
}

/// Checks every path component of `dest` under `base` for existing symlinks.
fn verify_no_symlink(base: &Path, dest: &Path) -> Result<()> {
    let rel = dest.strip_prefix(base).unwrap_or(dest);
    let mut checked = base.to_path_buf();
    for component in std::iter::once(None).chain(rel.components().map(Some)) {
        if let Some(component) = component {
            checked.push(component);
        }
        if fs::symlink_metadata(&checked).is_ok_and(|m| m.file_type().is_symlink()) {
            bail!(
                "refusing to overwrite symlink destination: {}",
                checked.display()
            );
        }
    }
    Ok(())
}

/// Where an archive entry goes, or `None` when it is outside every planned item.
/// Refuses to write through a symlink already present in the destination.
fn destination(name: &str, items: &[Item]) -> Result<Option<PathBuf>> {
    if name.is_empty() || is_ignored_entry(name) {
        return Ok(None);
    }
    for item in items {
        for (src, dst) in &item.extra_files {
            if src == name {
                let base = dst.parent().unwrap_or(&item.target);
                verify_no_symlink(base, dst)?;
                return Ok(Some(dst.clone()));
            }
        }
        match &item.mode {
            ExtractMode::Directory => {
                let rel = if item.prefix.is_empty() {
                    Some(name)
                } else {
                    name.strip_prefix(&item.prefix)
                        .and_then(|r| r.strip_prefix('/'))
                };
                let Some(rel) = rel.filter(|r| !r.is_empty()) else {
                    continue;
                };
                let dst = item.target.join(rel);
                verify_no_symlink(&item.target, &dst)?;
                return Ok(Some(dst));
            }
            ExtractMode::AcRootTree => {
                let rel = if item.prefix.is_empty() {
                    Some(name)
                } else {
                    name.strip_prefix(&item.prefix)
                        .and_then(|r| r.strip_prefix('/'))
                };
                let Some(rel) = rel.filter(|r| !r.is_empty()) else {
                    continue;
                };
                let Some(norm_rel) = normalize_ac_rel_path(rel) else {
                    continue;
                };
                let dst = item.target.join(norm_rel);
                verify_no_symlink(&item.target, &dst)?;
                return Ok(Some(dst));
            }
            ExtractMode::Files(pairs) => {
                if let Some((_, dst)) = pairs.iter().find(|(src, _)| src == name) {
                    let base = dst.parent().unwrap_or(&item.target);
                    verify_no_symlink(base, dst)?;
                    return Ok(Some(dst.clone()));
                }
            }
            ExtractMode::CopySourceFile => {}
        }
    }
    Ok(None)
}

fn write_file(out: &Path, data: &mut dyn Read) -> Result<()> {
    if let Some(p) = out.parent() {
        fs::create_dir_all(p)?;
    }
    io::copy(data, &mut File::create(out)?)?;
    Ok(())
}

/// Extracts the planned items. Existing files are overwritten (an update).
pub fn install(archive: &Path, items: &[Item]) -> Result<usize> {
    if let Some(unresolved) = items.iter().find(|i| i.needs_car) {
        bail!(
            "{} '{}' needs a target car before installing",
            unresolved.kind.label(),
            unresolved.id
        );
    }

    let fmt = format(archive)?;
    if fmt == Format::PlainIni {
        let mut written = 0;
        for item in items {
            if item.mode == ExtractMode::CopySourceFile {
                let base = item.target.parent().unwrap_or(Path::new("/"));
                verify_no_symlink(base, &item.target)?;
                if let Some(p) = item.target.parent() {
                    fs::create_dir_all(p)?;
                }
                fs::copy(archive, &item.target).with_context(|| {
                    format!(
                        "copying {} to {}",
                        archive.display(),
                        item.target.display()
                    )
                })?;
                written += 1;
            }
        }
        return Ok(written);
    }

    let mut written = 0;
    match fmt {
        Format::Zip => {
            let mut zip = zip::ZipArchive::new(File::open(archive)?)?;
            for i in 0..zip.len() {
                let mut f = zip.by_index(i)?;
                let Some(out) = destination(&archive_name(f.name())?, items)? else {
                    continue;
                };
                if f.is_dir() {
                    fs::create_dir_all(&out)?;
                } else {
                    write_file(&out, &mut f)?;
                    written += 1;
                }
            }
        }
        Format::SevenZ => {
            let mut reader = open_7z(archive)?;
            // The callback must return a sevenz error; keep ours intact instead.
            let mut failure = None;
            let result = reader.for_each_entries_with_decision(|entry, data| {
                if entry.is_anti_item() {
                    return Ok(sevenz_rust2::EntryDecision::Continue);
                }
                let step = (|| -> Result<()> {
                    let Some(out) = destination(&archive_name(entry.name())?, items)? else {
                        return Ok(());
                    };
                    if entry.is_directory() {
                        fs::create_dir_all(&out)?;
                    } else {
                        write_file(&out, data)?;
                        written += 1;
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
            result.context("cannot extract 7z archive")?;
        }
        Format::Rar => {
            let mut open = unrar::Archive::new(archive)
                .open_for_processing()
                .context("cannot read rar archive")?;
            while let Some(header) = open.read_header().context("cannot read rar archive")? {
                let entry = header.entry();
                if entry.is_encrypted() {
                    bail!("password-protected archives are not supported");
                }
                let out = if rar_is_link(entry) {
                    None
                } else {
                    destination(&archive_name(&rar_name(entry))?, items)?
                };
                open = match out {
                    Some(out) if entry.is_directory() => {
                        fs::create_dir_all(&out)?;
                        header.skip()?
                    }
                    Some(out) => {
                        if let Some(p) = out.parent() {
                            fs::create_dir_all(p)?;
                        }
                        let next = header
                            .extract_to(&out)
                            .with_context(|| format!("cannot extract {}", out.display()))?;
                        written += 1;
                        next
                    }
                    None => header.skip()?,
                };
            }
        }
        Format::PlainIni => unreachable!(),
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::TempDir;

    fn make_ac_root() -> TempDir {
        let dir = TempDir::new().unwrap();
        fs::create_dir_all(dir.path().join("content/cars/abarth500/skins")).unwrap();
        fs::create_dir_all(dir.path().join("content/cars/ks_porsche_911_gt3_r/sfx")).unwrap();
        fs::create_dir_all(dir.path().join("content/tracks")).unwrap();
        fs::create_dir_all(dir.path().join("system/cfg/ppfilters")).unwrap();
        fs::create_dir_all(dir.path().join("apps/python")).unwrap();
        fs::create_dir_all(dir.path().join("apps/lua")).unwrap();
        dir
    }

    fn write_zip(dir: &Path, name: &str, entries: &[(&str, &[u8])]) -> PathBuf {
        let path = dir.join(name);
        let file = File::create(&path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();
        for &(entry, bytes) in entries {
            zip.start_file(entry, opts).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        path
    }

    #[test]
    fn detects_and_installs_car_and_track() {
        let ac = make_ac_root();
        let work = TempDir::new().unwrap();
        let archive = write_zip(
            work.path(),
            "bundle.zip",
            &[
                ("content/cars/test_gt3/ui/ui_car.json", b"{\"name\":\"GT3\"}"),
                ("content/cars/test_gt3/data.acd", b"ACD"),
                ("content/tracks/test_circuit/ui/ui_track.json", b"{\"name\":\"Circuit\"}"),
                ("content/tracks/test_circuit/models.ini", b"[MODEL_0]\n"),
            ],
        );
        let items = plan(&archive, ac.path()).unwrap();
        assert_eq!(items.len(), 2);
        assert!(items.iter().any(|i| i.kind == Kind::Car && i.id == "test_gt3"));
        assert!(items.iter().any(|i| i.kind == Kind::Track && i.id == "test_circuit"));

        let written = install(&archive, &items).unwrap();
        assert_eq!(written, 4);
        assert!(ac.path().join("content/cars/test_gt3/data.acd").is_file());
        assert!(ac.path().join("content/tracks/test_circuit/models.ini").is_file());
    }

    #[test]
    fn detects_car_skin_with_car_path_and_bare_skin_requiring_car() {
        let ac = make_ac_root();
        let work = TempDir::new().unwrap();

        let with_car = write_zip(
            work.path(),
            "skin_with_car.zip",
            &[
                ("content/cars/abarth500/skins/racing_red/ui_skin.json", b"{}"),
                ("content/cars/abarth500/skins/racing_red/livery.png", b"PNG"),
            ],
        );
        let items = plan(&with_car, ac.path()).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, Kind::Skin);
        assert_eq!(items[0].id, "racing_red");
        assert!(!items[0].needs_car);
        assert_eq!(items[0].target_car.as_deref(), Some("abarth500"));
        assert_eq!(install(&with_car, &items).unwrap(), 2);
        assert!(ac.path().join("content/cars/abarth500/skins/racing_red/livery.png").is_file());

        let bare = write_zip(
            work.path(),
            "bare_skin.zip",
            &[
                ("carbon_livery/ui_skin.json", b"{}"),
                ("carbon_livery/preview.jpg", b"JPG"),
            ],
        );
        let mut items = plan(&bare, ac.path()).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, Kind::Skin);
        assert!(items[0].needs_car);
        assert!(install(&bare, &items).is_err());

        items[0].set_target_car(ac.path(), "abarth500").unwrap();
        assert!(!items[0].needs_car);
        assert_eq!(install(&bare, &items).unwrap(), 2);
        assert!(ac.path().join("content/cars/abarth500/skins/carbon_livery/preview.jpg").is_file());
    }

    #[test]
    fn detects_and_installs_pp_filters_archive_and_standalone_ini() {
        let ac = make_ac_root();
        let work = TempDir::new().unwrap();

        let archive = write_zip(
            work.path(),
            "pp_pack.zip",
            &[
                ("system/cfg/ppfilters/C13AEGIS.ini", b"[YEBIS]\nENABLED=1\n[AUTO_EXPOSURE]\nENABLED=1\n"),
                ("system/cfg/ppfilters/pure_scripts/C13AEGIS.lua", b"-- pure\n"),
            ],
        );
        let items = plan(&archive, ac.path()).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, Kind::PpFilter);
        assert_eq!(items[0].id, "C13AEGIS");
        assert_eq!(install(&archive, &items).unwrap(), 2);
        assert!(ac.path().join("system/cfg/ppfilters/C13AEGIS.ini").is_file());
        assert!(ac.path().join("system/cfg/ppfilters/pure_scripts/C13AEGIS.lua").is_file());

        // Standalone .ini file
        let ini_path = work.path().join("NaturalMod.ini");
        fs::write(&ini_path, "[YEBIS]\nENABLED=1\n[TONEMAPPING]\nEXPOSURE=1.0\n").unwrap();
        let items = plan(&ini_path, ac.path()).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, Kind::PpFilter);
        assert_eq!(items[0].id, "NaturalMod");
        assert_eq!(install(&ini_path, &items).unwrap(), 1);
        assert!(ac.path().join("system/cfg/ppfilters/NaturalMod.ini").is_file());

        // Non-PP-filter standalone .ini must be rejected
        let bad_ini = work.path().join("random.ini");
        fs::write(&bad_ini, "[GENERAL]\nFOO=BAR\n").unwrap();
        assert!(plan(&bad_ini, ac.path()).is_err());

        // Bare PP filter .ini inside a zip (no ppfilters/ parent folder)
        let bare_pp = write_zip(
            work.path(),
            "bare_pp.zip",
            &[("FilmicLook.ini", b"[YEBIS]\nENABLED=1\n[GLARE]\nQUALITY=3\n")],
        );
        let items = plan(&bare_pp, ac.path()).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, Kind::PpFilter);
        assert_eq!(items[0].id, "FilmicLook");
        assert_eq!(install(&bare_pp, &items).unwrap(), 1);
        assert!(ac.path().join("system/cfg/ppfilters/FilmicLook.ini").is_file());
    }

    #[test]
    fn detects_and_installs_python_and_lua_apps() {
        let ac = make_ac_root();
        let work = TempDir::new().unwrap();

        let py_zip = write_zip(
            work.path(),
            "helicorsa.zip",
            &[
                ("apps/python/helicorsa/helicorsa.py", b"import ac\n"),
                ("content/gui/icons/helicorsa_ON.png", b"PNG"),
            ],
        );
        let items = plan(&py_zip, ac.path()).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, Kind::PythonApp);
        assert_eq!(items[0].id, "helicorsa");
        assert_eq!(install(&py_zip, &items).unwrap(), 2);
        assert!(ac.path().join("apps/python/helicorsa/helicorsa.py").is_file());
        assert!(ac.path().join("content/gui/icons/helicorsa_ON.png").is_file());

        // Bare Lua app with manifest.ini + .lua
        let lua_zip = write_zip(
            work.path(),
            "comfy_map.zip",
            &[
                ("comfy_map/manifest.ini", b"[ABOUT]\nNAME = Comfy Map\n"),
                ("comfy_map/comfy_map.lua", b"function script.windowMain(dt) end\n"),
            ],
        );
        let items = plan(&lua_zip, ac.path()).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, Kind::LuaApp);
        assert_eq!(items[0].id, "comfy_map");
        assert_eq!(install(&lua_zip, &items).unwrap(), 2);
        assert!(ac.path().join("apps/lua/comfy_map/manifest.ini").is_file());
    }

    #[test]
    fn detects_and_installs_pure_weather_root_tree_with_case_normalization() {
        let ac = make_ac_root();
        let work = TempDir::new().unwrap();

        let pure = write_zip(
            work.path(),
            "Pure_2.05.zip",
            &[
                ("MODS/Pure/Extension/Weather/pure/weather.lua", b"-- pure\n"),
                ("MODS/Pure/Extension/weather-controllers/pure/controller.lua", b"-- ctrl\n"),
                ("MODS/Pure/Apps/Lua/PureConfig/manifest.ini", b"[ABOUT]\nNAME = Pure Config\n"),
                ("MODS/Pure/Apps/Lua/PureConfig/PureConfig.lua", b"-- cfg\n"),
                ("MODS/Pure/System/Cfg/PPFilters/pure.ini", b"[YEBIS]\nENABLED=1\n"),
                ("MODS/Pure/System/Cfg/PPFilters/Pure_Scripts/pure.lua", b"-- pp\n"),
            ],
        );
        let items = plan(&pure, ac.path()).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, Kind::Weather);
        assert_eq!(install(&pure, &items).unwrap(), 6);
        assert!(ac.path().join("extension/weather/pure/weather.lua").is_file());
        assert!(ac.path().join("extension/weather-controllers/pure/controller.lua").is_file());
        assert!(ac.path().join("apps/lua/PureConfig/PureConfig.lua").is_file());
        assert!(ac.path().join("system/cfg/ppfilters/pure.ini").is_file());
        assert!(ac.path().join("system/cfg/ppfilters/pure_scripts/pure.lua").is_file());
    }

    #[test]
    fn detects_and_installs_sound_mods() {
        let ac = make_ac_root();
        let work = TempDir::new().unwrap();

        // Auto-matched bare .bank by installed car ID
        let auto_sfx = write_zip(
            work.path(),
            "porsche_sfx.zip",
            &[
                ("ks_porsche_911_gt3_r.bank", b"RIFF"),
                ("GUIDs.txt", b"{123} bus:/\n"),
            ],
        );
        let items = plan(&auto_sfx, ac.path()).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, Kind::Sound);
        assert!(!items[0].needs_car);
        assert_eq!(items[0].target_car.as_deref(), Some("ks_porsche_911_gt3_r"));
        assert_eq!(install(&auto_sfx, &items).unwrap(), 2);
        assert!(ac.path().join("content/cars/ks_porsche_911_gt3_r/sfx/ks_porsche_911_gt3_r.bank").is_file());
        assert!(ac.path().join("content/cars/ks_porsche_911_gt3_r/sfx/GUIDs.txt").is_file());

        // Unmatched bare .bank requires target car
        let bare_sfx = write_zip(work.path(), "custom_v10.zip", &[("custom_v10.bank", b"RIFF")]);
        let mut items = plan(&bare_sfx, ac.path()).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, Kind::Sound);
        assert!(items[0].needs_car);
        items[0].set_target_car(ac.path(), "abarth500").unwrap();
        assert_eq!(install(&bare_sfx, &items).unwrap(), 1);
        assert!(ac.path().join("content/cars/abarth500/sfx/custom_v10.bank").is_file());

        // Global content/sfx sound mod
        let global_sfx = write_zip(work.path(), "global_sfx.zip", &[("content/sfx/common.bank", b"RIFF")]);
        let items = plan(&global_sfx, ac.path()).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, Kind::Sound);
        assert!(!items[0].needs_car);
        assert_eq!(install(&global_sfx, &items).unwrap(), 1);
        assert!(ac.path().join("content/sfx/common.bank").is_file());
    }

    #[test]
    fn rejects_path_traversal_and_symlink_destinations() {
        let ac = make_ac_root();
        let work = TempDir::new().unwrap();

        let bad_zip = write_zip(work.path(), "evil.zip", &[("../escape.txt", b"boom")]);
        assert!(plan(&bad_zip, ac.path()).is_err());

        #[cfg(unix)]
        {
            let outside = TempDir::new().unwrap();
            std::os::unix::fs::symlink(
                outside.path(),
                ac.path().join("system/cfg/ppfilters/evil_link.ini"),
            )
            .unwrap();
            let ini_path = work.path().join("evil_link.ini");
            fs::write(&ini_path, "[YEBIS]\nENABLED=1\n[AUTO_EXPOSURE]\nENABLED=1\n").unwrap();
            let items = plan(&ini_path, ac.path()).unwrap();
            assert!(install(&ini_path, &items).is_err());
        }
    }
}
