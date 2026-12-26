//! Managing installed Assetto Corsa Python apps (`apps/python` + `python.ini`)
//! and CSP Lua apps (`apps/lua` <-> `apps/lua-off`).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::content::natural_cmp;
use crate::ini::IniFile;
use crate::paths;

/// Official Kunos Simulazioni built-in Python tutorial apps (lowercased).
const STOCK_PYTHON_APPS: &[&str] = &["chat", "gmeter"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AppKind {
    Python,
    Lua,
}

impl AppKind {
    pub fn label(self) -> &'static str {
        match self {
            AppKind::Python => "Python",
            AppKind::Lua => "Lua",
        }
    }
}

#[derive(Debug, Clone)]
pub struct InstalledApp {
    pub kind: AppKind,
    /// Folder name under `apps/python/`, `apps/lua/`, or `apps/lua-off/`.
    pub id: String,
    /// Display name (`[ABOUT] NAME` from `manifest.ini` for Lua apps, else `id`).
    pub name: String,
    pub author: Option<String>,
    pub version: Option<String>,
    pub description: Option<String>,
    /// True if enabled (`ACTIVE=1` in `python.ini` for Python apps, or inside `apps/lua/` for Lua apps).
    pub enabled: bool,
    pub stock: bool,
    /// True if the expected entry script (`<id>.py` or `manifest.ini`/`.lua`) was found.
    pub entry_present: bool,
    pub dir: PathBuf,
    pub icon: Option<PathBuf>,
    pub size_bytes: u64,
    pub search_text: String,
}

#[derive(Debug, Clone, Default)]
pub struct ScanResult {
    pub apps: Vec<InstalledApp>,
    pub python_ini_path: Option<PathBuf>,
    pub warning: Option<String>,
}

/// Path to `<Documents/Assetto Corsa>/cfg/python.ini`.
pub fn python_ini_path(ac_root: &Path) -> Option<PathBuf> {
    Some(paths::documents_ac_dir(ac_root)?.join("cfg").join("python.ini"))
}

fn validate_id(id: &str) -> Result<()> {
    let mut components = Path::new(id).components();
    if !matches!(components.next(), Some(Component::Normal(_))) || components.next().is_some() {
        bail!("unsafe app identifier: {id}");
    }
    Ok(())
}

fn is_stock_python(id: &str) -> bool {
    let low = id.to_ascii_lowercase();
    STOCK_PYTHON_APPS.contains(&low.as_str())
}

fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    rd.flatten()
        .filter_map(|e| {
            let p = e.path();
            let name = e.file_name();
            if name.to_string_lossy().starts_with('.') {
                return None;
            }
            let ft = fs::symlink_metadata(&p).ok()?.file_type();
            (ft.is_dir() && !ft.is_symlink()).then_some(p)
        })
        .collect()
}

fn dir_size(path: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = fs::symlink_metadata(entry.path()) else {
                continue;
            };
            let ft = meta.file_type();
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                stack.push(entry.path());
            } else if ft.is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

fn parse_active_flag(value: &str) -> bool {
    let v = value.trim();
    v == "1" || v.eq_ignore_ascii_case("true")
}

/// Loads `[APP] ACTIVE=0|1` entries from `python.ini`, keyed by uppercased section name.
fn load_python_active_map(ini_path: &Path) -> Result<BTreeMap<String, bool>> {
    let ini = IniFile::load_or_default(ini_path)?;
    let mut map = BTreeMap::new();
    for section in ini.sections() {
        let active = section
            .get("ACTIVE")
            .or_else(|| {
                section
                    .entries()
                    .find(|(k, _)| k.eq_ignore_ascii_case("ACTIVE"))
                    .map(|(_, v)| v)
            })
            .is_some_and(parse_active_flag);
        map.insert(section.name.to_ascii_uppercase(), active);
    }
    Ok(map)
}

fn find_python_icon(ac_root: &Path, dir: &Path, id: &str) -> Option<PathBuf> {
    let id_low = id.to_ascii_lowercase();
    // 1. Standard AC taskbar icon: `content/gui/icons/<APP>_ON.png` (case-insensitive)
    let icons_dir = ac_root.join("content").join("gui").join("icons");
    if let Ok(rd) = fs::read_dir(&icons_dir) {
        let target_on = format!("{id_low}_on.png");
        let target_plain = format!("{id_low}.png");
        let mut fallback = None;
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let name_low = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name_low == target_on {
                return Some(p);
            }
            if name_low == target_plain {
                fallback = Some(p);
            }
        }
        if fallback.is_some() {
            return fallback;
        }
    }
    // 2. Icon inside the app folder (`icon.png`, `<id>.png`)
    for candidate in ["icon.png", &format!("{id}.png")] {
        let p = dir.join(candidate);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn has_python_entry(dir: &Path, id: &str) -> bool {
    let expected = format!("{}.py", id.to_ascii_lowercase());
    let Ok(rd) = fs::read_dir(dir) else {
        return false;
    };
    rd.flatten().any(|e| {
        e.path().is_file() && e.file_name().to_string_lossy().to_ascii_lowercase() == expected
    })
}

fn clean_meta(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim().trim_matches('"').trim();
    (!s.is_empty()).then(|| s.to_owned())
}

fn inspect_lua_app(dir: &Path, enabled: bool) -> InstalledApp {
    let id = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let manifest_path = dir.join("manifest.ini");
    let mut name = id.clone();
    let mut author = None;
    let mut version = None;
    let mut description = None;
    let mut entry_present = manifest_path.is_file();

    if entry_present
        && let Ok(ini) = IniFile::load(&manifest_path)
        && let Some(about) = ini
            .sections()
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case("ABOUT"))
    {
        let get_ci = |key: &str| {
            about
                .entries()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| v)
        };
        if let Some(n) = clean_meta(get_ci("NAME")) {
            name = n;
        }
        author = clean_meta(get_ci("AUTHOR"));
        version = clean_meta(get_ci("VERSION"));
        description = clean_meta(get_ci("DESCRIPTION"));
    }
    if !entry_present
        && let Ok(rd) = fs::read_dir(dir)
    {
        entry_present = rd.flatten().any(|e| {
            e.path().is_file()
                && e.path()
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("lua"))
        });
    }

    let icon = ["icon.png", "preview.png"]
        .into_iter()
        .map(|f| dir.join(f))
        .find(|p| p.is_file());

    let mut search_parts = vec![name.to_ascii_lowercase(), id.to_ascii_lowercase(), "lua".into()];
    if let Some(a) = &author {
        search_parts.push(a.to_ascii_lowercase());
    }
    if let Some(d) = &description {
        search_parts.push(d.to_ascii_lowercase());
    }

    InstalledApp {
        kind: AppKind::Lua,
        id,
        name,
        author,
        version,
        description,
        enabled,
        stock: false,
        entry_present,
        dir: dir.to_path_buf(),
        icon,
        size_bytes: dir_size(dir),
        search_text: search_parts.join(" "),
    }
}

/// Scans all installed Python apps (`apps/python`) and Lua apps (`apps/lua` and `apps/lua-off`).
pub fn scan(ac_root: &Path) -> ScanResult {
    let ini_path = python_ini_path(ac_root);
    let mut warning = None;
    let py_active = match &ini_path {
        Some(path) => match load_python_active_map(path) {
            Ok(map) => map,
            Err(e) => {
                warning = Some(format!("Could not read python.ini: {e:#}"));
                BTreeMap::new()
            }
        },
        None => {
            warning = Some(
                "AC Documents folder not found; launch Assetto Corsa once to manage python.ini."
                    .into(),
            );
            BTreeMap::new()
        }
    };

    let mut apps = Vec::new();

    // Python apps
    for dir in subdirs(&ac_root.join("apps").join("python")) {
        let id = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if id.is_empty()
            || id.eq_ignore_ascii_case("system")
            || id.eq_ignore_ascii_case("__pycache__")
        {
            continue;
        }
        let enabled = py_active
            .get(&id.to_ascii_uppercase())
            .copied()
            .unwrap_or(false);
        let entry_present = has_python_entry(&dir, &id);
        let icon = find_python_icon(ac_root, &dir, &id);
        let stock = is_stock_python(&id);
        let search_text = format!("{} python", id.to_ascii_lowercase());
        apps.push(InstalledApp {
            kind: AppKind::Python,
            name: id.clone(),
            id,
            author: None,
            version: None,
            description: None,
            enabled,
            stock,
            entry_present,
            dir: dir.clone(),
            icon,
            size_bytes: dir_size(&dir),
            search_text,
        });
    }

    // Lua apps (enabled in `apps/lua`, disabled in `apps/lua-off`)
    for dir in subdirs(&ac_root.join("apps").join("lua")) {
        apps.push(inspect_lua_app(&dir, true));
    }
    for dir in subdirs(&ac_root.join("apps").join("lua-off")) {
        apps.push(inspect_lua_app(&dir, false));
    }

    apps.sort_by(|a, b| {
        natural_cmp(&a.name, &b.name)
            .then_with(|| a.kind.cmp(&b.kind))
            .then_with(|| a.id.cmp(&b.id))
            .then_with(|| b.enabled.cmp(&a.enabled))
    });

    ScanResult {
        apps,
        python_ini_path: ini_path,
        warning,
    }
}

fn save_ini_atomic(ini: &IniFile, path: &Path) -> Result<()> {
    let parent = path
        .parent()
        .context("python.ini path has no parent directory")?;
    fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    let tmp = parent.join(format!(".python.ini.{}.tmp", std::process::id()));
    fs::write(&tmp, ini.to_string()).with_context(|| format!("writing {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))?;
    Ok(())
}

/// Enables or disables a Python app (in `python.ini`) or Lua app (moving between
/// `apps/lua` and `apps/lua-off`).
pub fn set_enabled(ac_root: &Path, kind: AppKind, id: &str, enable: bool) -> Result<()> {
    validate_id(id)?;
    match kind {
        AppKind::Python => {
            let ini_path = python_ini_path(ac_root).context(
                "AC Documents folder not found; launch Assetto Corsa once to create python.ini",
            )?;
            let mut ini = IniFile::load_or_default(&ini_path)?;
            let existing_name = ini
                .sections()
                .iter()
                .find(|s| s.name.eq_ignore_ascii_case(id))
                .map(|s| s.name.clone());
            let section_name = existing_name.unwrap_or_else(|| id.to_ascii_uppercase());
            ini.section_mut(&section_name).set_bool("ACTIVE", enable);
            save_ini_atomic(&ini, &ini_path)
        }
        AppKind::Lua => {
            let (src_parent, dst_parent) = if enable {
                (
                    ac_root.join("apps").join("lua-off"),
                    ac_root.join("apps").join("lua"),
                )
            } else {
                (
                    ac_root.join("apps").join("lua"),
                    ac_root.join("apps").join("lua-off"),
                )
            };
            let src = src_parent.join(id);
            let dst = dst_parent.join(id);
            let meta = fs::symlink_metadata(&src)
                .with_context(|| format!("missing Lua app folder {}", src.display()))?;
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                bail!("refusing to move non-directory or symlink {}", src.display());
            }
            if dst.exists() || fs::symlink_metadata(&dst).is_ok() {
                bail!(
                    "destination already exists: {} (resolve the duplicate folder first)",
                    dst.display()
                );
            }
            fs::create_dir_all(&dst_parent)
                .with_context(|| format!("creating {}", dst_parent.display()))?;
            fs::rename(&src, &dst)
                .with_context(|| format!("moving {} to {}", src.display(), dst.display()))?;
            Ok(())
        }
    }
}

/// Permanently deletes an installed Python or Lua app folder.
/// Refuses to delete Kunos built-in Python apps or symlinks.
pub fn delete_app(ac_root: &Path, kind: AppKind, id: &str, enabled: bool) -> Result<()> {
    validate_id(id)?;
    if kind == AppKind::Python && is_stock_python(id) {
        bail!("refusing to delete built-in Kunos Python app: {id}");
    }
    let parent = match (kind, enabled) {
        (AppKind::Python, _) => ac_root.join("apps").join("python"),
        (AppKind::Lua, true) => ac_root.join("apps").join("lua"),
        (AppKind::Lua, false) => ac_root.join("apps").join("lua-off"),
    };
    let dir = parent.join(id);
    let meta = fs::symlink_metadata(&dir)
        .with_context(|| format!("missing app folder {}", dir.display()))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        bail!("refusing to delete symlink or non-directory {}", dir.display());
    }
    let canon_parent = fs::canonicalize(&parent)
        .with_context(|| format!("resolving parent {}", parent.display()))?;
    let canon_dir = fs::canonicalize(&dir)
        .with_context(|| format!("resolving app folder {}", dir.display()))?;
    if canon_dir.parent() != Some(canon_parent.as_path()) {
        bail!(
            "refusing to delete path outside apps directory: {}",
            dir.display()
        );
    }
    fs::remove_dir_all(&dir).with_context(|| format!("deleting {}", dir.display()))?;

    // Best-effort cleanup of python.ini section on delete.
    if kind == AppKind::Python
        && let Some(ini_path) = python_ini_path(ac_root)
        && ini_path.exists()
        && let Ok(mut ini) = IniFile::load(&ini_path)
    {
        let existing: Vec<String> = ini
            .sections()
            .iter()
            .filter(|s| s.name.eq_ignore_ascii_case(id))
            .map(|s| s.name.clone())
            .collect();
        if !existing.is_empty() {
            for name in existing {
                ini.remove_section(&name);
            }
            let _ = save_ini_atomic(&ini, &ini_path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn make_steam_ac() -> (TempDir, PathBuf, PathBuf) {
        let tmp = TempDir::new().unwrap();
        let steamapps = tmp.path().join("steamapps");
        let ac = steamapps.join("common/assettocorsa");
        let cfg = steamapps
            .join("compatdata/244210/pfx/drive_c/users/steamuser/Documents/Assetto Corsa/cfg");
        fs::create_dir_all(ac.join("apps/python/Chat")).unwrap();
        fs::create_dir_all(ac.join("apps/python/helicorsa")).unwrap();
        fs::create_dir_all(ac.join("apps/lua/comfy_map")).unwrap();
        fs::create_dir_all(ac.join("apps/lua-off/SetupLab")).unwrap();
        fs::create_dir_all(&cfg).unwrap();
        fs::write(ac.join("apps/python/Chat/Chat.py"), "import ac\n").unwrap();
        fs::write(ac.join("apps/python/helicorsa/helicorsa.py"), "import ac\n").unwrap();
        fs::write(
            ac.join("apps/lua/comfy_map/manifest.ini"),
            "[ABOUT]\nNAME = Comfy Map\nAUTHOR = Comfy\nVERSION = 1.4\nDESCRIPTION = Map overlay\n",
        )
        .unwrap();
        fs::write(ac.join("apps/lua/comfy_map/comfy_map.lua"), "-- lua\n").unwrap();
        fs::write(
            ac.join("apps/lua-off/SetupLab/manifest.ini"),
            "[ABOUT]\nNAME = SetupLab\nAUTHOR = Community\n",
        )
        .unwrap();
        fs::write(ac.join("apps/lua-off/SetupLab/SetupLab.lua"), "-- lua\n").unwrap();
        let ini = cfg.join("python.ini");
        fs::write(&ini, "[Chat]\nACTIVE=1\n\n[HELICORSA]\nACTIVE=0\n").unwrap();
        (tmp, ac, ini)
    }

    #[test]
    fn scans_python_and_lua_apps_with_metadata() {
        let (_tmp, ac, ini) = make_steam_ac();
        let res = scan(&ac);
        assert_eq!(res.python_ini_path.as_deref(), Some(ini.as_path()));
        assert_eq!(res.apps.len(), 4);

        let chat = res.apps.iter().find(|a| a.id == "Chat").unwrap();
        assert_eq!(chat.kind, AppKind::Python);
        assert!(chat.enabled);
        assert!(chat.stock);
        assert!(chat.entry_present);

        let heli = res.apps.iter().find(|a| a.id == "helicorsa").unwrap();
        assert_eq!(heli.kind, AppKind::Python);
        assert!(!heli.enabled);
        assert!(!heli.stock);

        let comfy = res.apps.iter().find(|a| a.id == "comfy_map").unwrap();
        assert_eq!(comfy.kind, AppKind::Lua);
        assert!(comfy.enabled);
        assert_eq!(comfy.name, "Comfy Map");
        assert_eq!(comfy.author.as_deref(), Some("Comfy"));
        assert_eq!(comfy.version.as_deref(), Some("1.4"));

        let setup = res.apps.iter().find(|a| a.id == "SetupLab").unwrap();
        assert_eq!(setup.kind, AppKind::Lua);
        assert!(!setup.enabled);
    }

    #[test]
    fn toggles_python_ini_and_lua_folders() {
        let (_tmp, ac, ini) = make_steam_ac();

        // Enable helicorsa (existing section) and a new Python app (creates UPPERCASE section)
        set_enabled(&ac, AppKind::Python, "helicorsa", true).unwrap();
        let text = fs::read_to_string(&ini).unwrap();
        assert!(text.contains("[HELICORSA]"));
        let res = scan(&ac);
        assert!(res.apps.iter().find(|a| a.id == "helicorsa").unwrap().enabled);

        // Preserve existing mixed-case section name `[Chat]`
        set_enabled(&ac, AppKind::Python, "Chat", false).unwrap();
        let text = fs::read_to_string(&ini).unwrap();
        assert!(text.contains("[Chat]"));
        assert!(!scan(&ac).apps.iter().find(|a| a.id == "Chat").unwrap().enabled);

        // Disable & re-enable Lua app
        set_enabled(&ac, AppKind::Lua, "comfy_map", false).unwrap();
        assert!(ac.join("apps/lua-off/comfy_map").is_dir());
        assert!(!ac.join("apps/lua/comfy_map").exists());
        set_enabled(&ac, AppKind::Lua, "comfy_map", true).unwrap();
        assert!(ac.join("apps/lua/comfy_map").is_dir());

        // Duplicate folder collision is rejected
        fs::create_dir_all(ac.join("apps/lua-off/comfy_map")).unwrap();
        assert!(set_enabled(&ac, AppKind::Lua, "comfy_map", false).is_err());
    }

    #[test]
    fn protects_stock_and_cleans_up_deleted_apps() {
        let (_tmp, ac, ini) = make_steam_ac();

        // Refuses to delete stock Kunos Python apps
        assert!(delete_app(&ac, AppKind::Python, "Chat", true).is_err());
        assert!(ac.join("apps/python/Chat").is_dir());

        // Deletes non-stock Python app and cleans its python.ini section
        delete_app(&ac, AppKind::Python, "helicorsa", false).unwrap();
        assert!(!ac.join("apps/python/helicorsa").exists());
        let text = fs::read_to_string(&ini).unwrap();
        assert!(!text.contains("[HELICORSA]"));

        // Deletes disabled Lua app
        delete_app(&ac, AppKind::Lua, "SetupLab", false).unwrap();
        assert!(!ac.join("apps/lua-off/SetupLab").exists());

        // Rejects path traversal IDs
        assert!(delete_app(&ac, AppKind::Lua, "../escape", true).is_err());
    }
}
