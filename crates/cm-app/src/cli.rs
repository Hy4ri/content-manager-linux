//! Command-line tools, handy for scripting and headless checks.

use std::path::{Path, PathBuf};

use ac_core::{acd, apps, content, csp_releases, doctor, install, online, paths, results, setups};

const USAGE: &str = "\
usage: cm-rs [command]

With no command, opens the GUI.

  acd unpack <data.acd> [out_dir]   decrypt data.acd (default: <car>/data)
  acd pack <data_dir> [data.acd]    encrypt a data folder (default: <car>/data.acd)
  list cars|tracks|events|apps|pbs [ac_root]   list installed content, apps, or personal bests
  apps enable|disable <id> [ac_root]       toggle a Python or Lua app
  check [cars|tracks] [ac_root]            detect missing items in cars/tracks
  csp list                                 fetch official CSP release manifest
  csp info <version>                       show CSP build number and changelog
  csp install <version> [ac_root]          download/install CSP with rollback backup
  csp backups [ac_root]                    list CSP rollback snapshots
  csp rollback [snapshot_id] [ac_root]     roll back CSP to a previous snapshot
  install <mod.zip|7z|rar|ini> [ac_root] [--car <car_id>]
                                    install cars, tracks, skins, PP filters, apps, weather, or sounds
  online list [count]               busiest lobby servers with ping
  online info <host:http_port>      one server: session, cars, free slots
  online join <host:http_port> <car> [password]
                                    join a server with your Drive settings
  uri <acmanager://...>             parse and print an acmanager:// link
  where                             show detected paths

Passing an acmanager://... link directly opens the GUI on that server or mod.";

fn steam_id() -> anyhow::Result<String> {
    online::steam_id().ok_or_else(|| anyhow::anyhow!("no Steam account found; sign in to Steam once"))
}

fn online_list(count: usize) -> anyhow::Result<()> {
    let started = std::time::Instant::now();
    let list = online::fetch_lobby(&steam_id()?)?;
    let fetched = started.elapsed();
    if let Some(e) = &list.cache_error {
        eprintln!("warning: couldn't cache the server list: {e:#}");
    }
    let mut servers = list.servers;
    servers.sort_by_key(|s| std::cmp::Reverse(s.clients));
    let pinger = online::Pinger::start(servers.iter().filter_map(|s| s.udp_addr()).collect())?;
    while !pinger.is_done() {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let pings = pinger.results();
    servers.sort_by(|a, b| b.clients.cmp(&a.clients).then_with(|| a.name.cmp(&b.name)));
    let with_players = servers.iter().filter(|s| s.clients > 0).count();
    println!("{} servers ({with_players} with players, {} answered ping), lobby {:.1}s, total {:.1}s", servers.len(), pings.len(), fetched.as_secs_f64(), started.elapsed().as_secs_f64());
    for s in servers.iter().take(count) {
        let ping = s.udp_addr().and_then(|a| pings.get(&a)).map(|ms| format!("{ms}ms")).unwrap_or_else(|| "-".into());
        let name: String = s.name.chars().take(48).collect();
        println!("{:>5} {:>3}/{:<3} {:<3}{:<21} {:<30} {}", ping, s.clients, s.max_clients, if s.password { "pw " } else { "" }, s.address(), s.track, name);
    }
    Ok(())
}

fn online_info(address: &str) -> anyhow::Result<()> {
    let (ip, port) = online::resolve(address)?;
    let s = online::server_info(&ip, port)?;
    println!("{}
  {} · {} · {}/{} drivers · {} · tcp {} udp {}", s.name, s.track, s.session.label(), s.clients, s.max_clients, if s.password { "password" } else { "open" }, s.tcp_port, s.udp_port);
    if let Some(p) = &s.powered_by { println!("  powered by {p}"); }
    let guid = steam_id()?;
    let slots = online::car_slots(&ip, port, &guid)?;
    for car in &s.cars {
        let of: Vec<_> = slots.iter().filter(|c| c.model.eq_ignore_ascii_case(car)).collect();
        println!("  {car:<40} {} free of {}", of.iter().filter(|c| !c.connected).count(), of.len());
    }
    match online::details(&ip, s.details_port(), &guid) {
        Ok(d) => println!("  CSP features: {}", if d.features.is_empty() { "none".into() } else { d.features.join(", ") }),
        Err(e) => println!("  no extended info ({e:#})"),
    }
    Ok(())
}

fn online_join(address: &str, car: &str, password: &str) -> anyhow::Result<()> {
    let settings = ac_core::settings::Settings::load()?;
    let r = root(None)?;
    let (ip, port) = online::resolve(address)?;
    let guid = steam_id()?;
    let s = online::server_info(&ip, port)?;
    anyhow::ensure!(s.pickup, "{} uses booking, which cm-rs doesn't support yet", s.name);
    anyhow::ensure!(!s.password || !password.is_empty(), "{} needs a password", s.name);
    let tracks = content::track_entries(&content::scan_tracks(&r));
    let (track, layout) = online::match_track(&s.track, tracks.iter().map(|t| (t.track_id.as_str(), t.layout.layout_id.as_deref())))
        .ok_or_else(|| anyhow::anyhow!("track {} isn't installed", s.track))?;
    let slots = online::car_slots(&ip, port, &guid)?;
    let slot = slots.iter().find(|c| c.model.eq_ignore_ascii_case(car) && !c.connected)
        .ok_or_else(|| anyhow::anyhow!("no free {car} on this server"))?;
    let installed = content::scan_cars(&r).into_iter().find(|c| c.id.eq_ignore_ascii_case(car))
        .ok_or_else(|| anyhow::anyhow!("car {car} isn't installed"))?;
    let skin = installed.skins.iter().find(|k| k.id.eq_ignore_ascii_case(&slot.skin)).or(installed.skins.first())
        .map(|k| k.id.clone()).unwrap_or_default();
    let features = online::details(&ip, s.details_port(), &guid).map(|d| d.features).unwrap_or_default();
    let base = settings.last_quick_drive.clone().unwrap_or_default();
    let mut q = online::quick_drive_for(&base, &installed.id, &skin, &track, layout.as_deref());
    q.driver_name = settings.driver_name.clone();
    q.nationality = settings.nationality.clone();
    let join = online::Join {
        server_ip: ip.clone(), tcp_port: s.tcp_port, http_port: port, server_name: s.name.clone(),
        car: installed.id.clone(), driver_name: settings.driver_name.clone(), guid, password: password.to_owned(), features,
    };
    ac_core::launch::write_online_race_ini(&r, &q, &join)?;
    let since = std::time::SystemTime::now();
    let opts = ac_core::launch::LaunchOptions { proton: settings.proton.clone(), input: settings.proton_input.clone() };
    println!("joining {} with {}/{skin}…", s.name, installed.id);
    let status = ac_core::launch::start(&r, &opts)?.wait()?;
    let outcome = online::join_outcome(&r, since);
    online::clear_remote(&r)?;
    println!("game exited ({status}); {}", outcome.map(|o| o.message()).unwrap_or_else(|| "no game log for this launch".into()));
    Ok(())
}

fn root(arg: Option<&&str>) -> anyhow::Result<PathBuf> {
    let configured = match arg {
        Some(arg) => Some(PathBuf::from(arg)),
        None => ac_core::settings::Settings::load()?.ac_root,
    };
    configured.or_else(paths::find_ac_root).ok_or_else(|| anyhow::anyhow!("Assetto Corsa not found; pass its folder"))
}

fn check_content(args: &[&str]) -> anyhow::Result<()> {
    let (check_cars, check_tracks, ac_arg) = match args {
        ["cars", rest @ ..] => (true, false, rest.first()),
        ["tracks", rest @ ..] => (false, true, rest.first()),
        [other, ..] => (true, true, Some(other)),
        [] => (true, true, None),
    };
    let r = root(ac_arg)?;
    let mut checked_cars = 0usize;
    let mut checked_tracks = 0usize;
    let mut affected = 0usize;
    let mut total_errors = 0usize;
    let mut total_warnings = 0usize;

    if check_cars {
        let cars = content::scan_cars(&r);
        checked_cars = cars.len();
        for car in &cars {
            if car.health.is_ok() {
                continue;
            }
            affected += 1;
            total_errors += car.health.error_count();
            total_warnings += car.health.warning_count();
            println!("[CAR] {} ({}) - {}", car.name, car.id, car.health.summary());
            for issue in &car.health.issues {
                println!("  {:<8} {:<26} {}", issue.severity.label().to_uppercase(), issue.item, issue.detail);
            }
        }
    }

    if check_tracks {
        let tracks = content::track_entries(&content::scan_tracks(&r));
        checked_tracks = tracks.len();
        for entry in &tracks {
            if entry.layout.health.is_ok() {
                continue;
            }
            affected += 1;
            total_errors += entry.layout.health.error_count();
            total_warnings += entry.layout.health.warning_count();
            println!("[TRACK] {} ({}) - {}", entry.layout.name, entry.key(), entry.layout.health.summary());
            for issue in &entry.layout.health.issues {
                println!("  {:<8} {:<26} {}", issue.severity.label().to_uppercase(), issue.item, issue.detail);
            }
        }
    }

    let mut scope = Vec::new();
    if check_cars {
        scope.push(format!("{checked_cars} cars"));
    }
    if check_tracks {
        scope.push(format!("{checked_tracks} track layouts"));
    }
    println!(
        "Checked {}: {} with issues ({} critical, {} warnings)",
        scope.join(", "),
        affected,
        total_errors,
        total_warnings
    );
    Ok(())
}

pub fn run(args: &[String]) -> i32 {
    match run_inner(args) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("error: {e:#}");
            1
        }
    }
}

fn run_inner(args: &[String]) -> anyhow::Result<()> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["acd", "unpack", file, rest @ ..] => {
            let file = Path::new(file);
            let out = rest.first().map(PathBuf::from).unwrap_or_else(|| file.with_file_name("data"));
            let n = acd::unpack(file, &out)?;
            println!("unpacked {n} files to {}", out.display());
        }
        ["acd", "pack", dir, rest @ ..] => {
            let dir = Path::new(dir);
            let out = rest.first().map(PathBuf::from).unwrap_or_else(|| dir.with_file_name("data.acd"));
            let n = acd::pack(dir, &out)?;
            println!("packed {n} files into {}", out.display());
        }
        ["list", "cars", rest @ ..] => {
            for c in content::scan_cars(&root(rest.first())?) {
                println!("{:<40} {}", c.id, c.name);
            }
        }
        ["list", "tracks", rest @ ..] => {
            let r = root(rest.first())?;
            for t in content::track_entries(&content::scan_tracks(&r)) {
                println!("{:<40} {}", t.key(), t.layout.name);
            }
        }
        ["list", "events", rest @ ..] => {
            let root = root(rest.first())?;
            let catalog = ac_core::events::scan(&root);
            let progress = ac_core::events::Progress::load(&root)?;
            println!("{} series / {} career events / {} special events", catalog.series.len(), catalog.series.iter().map(|s| s.events.len()).sum::<usize>(), catalog.special.len());
            for series in &catalog.series {
                println!("{}: {} — {}", series.id, series.name, if series.completed(&progress) { "complete" } else if series.unlocked(&progress) { "unlocked" } else { "locked" });
                for opponent in &series.opponents {
                    println!("  {}: {} / {} / AI {}%", opponent.id, opponent.name, opponent.car, opponent.level);
                }
                for event in &series.events {
                    println!("  {}: {} / {} / {} — medal {}", event.id, event.name, event.car, event.track, progress.get(&event.id).medal);
                }
            }
            for event in &catalog.special {
                println!("{}: {} / {} / {} — medal {}", event.id, event.name, event.car, event.track, progress.get(&event.id).medal);
            }
            for error in &catalog.errors { eprintln!("{error}"); }
            anyhow::ensure!(catalog.errors.is_empty(), "Catalog contains unreadable events");
        }
        ["list", "pbs", rest @ ..] => {
            let r = root(rest.first()).ok();
            let store = results::ResultsStore::load().unwrap_or_default();
            let merged = results::load_merged_personal_bests(&store, r.as_deref());
            if let Some(err) = &merged.ini_error {
                eprintln!("warning: couldn't read personalbest.ini: {err}");
            }
            let all_setups = r.as_deref().map(setups::list_all).unwrap_or_default();
            let tracks = r
                .as_deref()
                .map(|root| content::track_entries(&content::scan_tracks(root)))
                .unwrap_or_default();
            println!(
                "{} personal best(s) across {} track(s) ({} from personalbest.ini, {} from history)",
                merged.entries.len(),
                merged.track_records.len(),
                merged.ini_count,
                merged.history_count
            );
            let mut last_track = String::new();
            let mut rank = 0usize;
            for pb in &merged.entries {
                let tk = results::normalize_track_key(&pb.track);
                if tk != last_track {
                    last_track = tk;
                    rank = 1;
                } else {
                    rank += 1;
                }
                let delta = merged
                    .delta_to_track_best(&pb.track, pb.best_lap_ms)
                    .map(|d| if d == 0 { "BEST".to_owned() } else { results::format_delta_ms(d) })
                    .unwrap_or_else(|| "-".into());
                let base_track = tracks
                    .iter()
                    .find(|t| {
                        let tid = t.track_id.to_ascii_lowercase();
                        match &t.layout.layout_id {
                            Some(lid) => {
                                let lid_low = lid.to_ascii_lowercase();
                                let k = results::normalize_track_key(&pb.track);
                                k == format!("{tid}-{lid_low}") || k == format!("{tid}_{lid_low}")
                            }
                            None => results::normalize_track_key(&pb.track) == tid,
                        }
                    })
                    .map(|t| t.track_id.as_str());
                let setup_count = results::linked_setups(&all_setups, &pb.car, &pb.track, base_track).len();
                let origin = match pb.origin {
                    results::PbOrigin::PersonalBestIni => "ac",
                    results::PbOrigin::ResultsHistory => "cm",
                    results::PbOrigin::Both => "ac+cm",
                };
                println!(
                    "#{:<2} {:<34} {:<30} {:>10} {:>10} {:<6} {} setup(s)",
                    rank,
                    pb.track,
                    pb.car,
                    results::format_lap_ms(pb.best_lap_ms),
                    delta,
                    origin,
                    setup_count,
                );
            }
        }
        ["list", "apps", rest @ ..] => {
            let r = root(rest.first())?;
            let scan = apps::scan(&r);
            if let Some(w) = &scan.warning {
                eprintln!("warning: {w}");
            }
            for app in &scan.apps {
                println!(
                    "{:<8} {:<9} {:<28} {}",
                    app.kind.label(),
                    if app.enabled { "enabled" } else { "disabled" },
                    app.id,
                    app.name
                );
            }
        }
        ["apps", action @ ("enable" | "disable"), id, rest @ ..] => {
            let r = root(rest.first())?;
            let enable = *action == "enable";
            let scan = apps::scan(&r);
            let found = scan
                .apps
                .iter()
                .find(|a| a.id.eq_ignore_ascii_case(id))
                .ok_or_else(|| anyhow::anyhow!("app '{id}' not found in apps/python or apps/lua"))?;
            apps::set_enabled(&r, found.kind, &found.id, enable)?;
            println!(
                "{} {} app {}",
                if enable { "enabled" } else { "disabled" },
                found.kind.label(),
                found.id
            );
        }
        ["check", rest @ ..] => check_content(rest)?,
        ["install", archive, rest @ ..] => {
            let mut ac_root_arg: Option<&str> = None;
            let mut car_override: Option<&str> = None;
            let mut i = 0;
            while i < rest.len() {
                if rest[i] == "--car" {
                    car_override = rest.get(i + 1).copied();
                    anyhow::ensure!(car_override.is_some(), "--car requires a car folder ID");
                    i += 2;
                } else if ac_root_arg.is_none() {
                    ac_root_arg = Some(rest[i]);
                    i += 1;
                } else {
                    anyhow::bail!("unexpected argument: {}", rest[i]);
                }
            }
            let r = root(ac_root_arg.as_ref())?;
            let archive = Path::new(archive);
            let mut items = install::plan(archive, &r)?;
            for item in &mut items {
                if item.needs_car {
                    if let Some(car_id) = car_override {
                        item.set_target_car(&r, car_id)?;
                    } else {
                        anyhow::bail!(
                            "{} '{}' has no car folder in the archive; pass --car <car_id>",
                            item.kind.label(),
                            item.id
                        );
                    }
                }
            }
            for i in &items {
                let extra = i
                    .detail
                    .as_deref()
                    .map(|d| format!(" [{d}]"))
                    .unwrap_or_default();
                println!(
                    "{} {} -> {}{}{}",
                    i.kind.label(),
                    i.id,
                    i.target.display(),
                    extra,
                    if i.exists { " (update)" } else { "" }
                );
            }
            let n = install::install(archive, &items)?;
            if let Err(e) = ac_core::mods::record_install(&r, archive, &items) {
                eprintln!("warning: couldn't update mod manifest: {e:#}");
            }
            println!("wrote {n} files");
        }
        ["csp", "list"] => {
            let manifest = csp_releases::fetch_manifest()?;
            println!(
                "{} CSP releases (recommended: {}, latest: {})",
                manifest.releases.len(),
                manifest.recommended_version.as_deref().unwrap_or("-"),
                manifest.latest_version.as_deref().unwrap_or("-"),
            );
            for rel in &manifest.releases {
                let mut flags = Vec::new();
                if rel.is_recommended {
                    flags.push("recommended");
                }
                if rel.is_latest {
                    flags.push("latest");
                }
                if !rel.is_recommended {
                    flags.push(rel.tag.label());
                }
                if rel.is_cached() {
                    flags.push("cached");
                }
                println!(
                    "  v{:<10} {:>10}  [{}]",
                    rel.version,
                    rel.size_text,
                    flags.join(", ")
                );
            }
        }
        ["csp", "info", version] => {
            let info = csp_releases::fetch_release_info(version)?;
            println!(
                "CSP v{} (build: {}, size: {})",
                info.version,
                info.build.map(|b| b.to_string()).unwrap_or_else(|| "unknown".into()),
                info.size_text.as_deref().unwrap_or("unknown"),
            );
            for line in &info.changelog {
                println!("  {line}");
            }
        }
        ["csp", "install", version, rest @ ..] => {
            let r = root(rest.first())?;
            let outcome = doctor::install_csp_online(version, None, &r, |_| {})?;
            let ver = outcome.installed_version.as_deref().unwrap_or(version);
            println!(
                "installed CSP {ver}{} ({} files copied, {} old removed, backup {})",
                if outcome.from_cache { " (cached)" } else { "" },
                outcome.files_copied,
                outcome.files_removed,
                outcome.backup_id,
            );
        }
        ["csp", "backups", rest @ ..] => {
            let r = root(rest.first())?;
            let backups = doctor::list_csp_backups(&r);
            if backups.is_empty() {
                println!("no CSP rollback snapshots for {}", r.display());
            } else {
                for b in backups {
                    println!(
                        "{}  restore={}  backed_up={}  added={}  bytes={}",
                        b.id,
                        b.restore_label(),
                        b.backed_up_files.len(),
                        b.added_files.len(),
                        b.size_bytes,
                    );
                }
            }
        }
        ["csp", "rollback", rest @ ..] => {
            let (snap_arg, ac_arg): (Option<&str>, Option<&str>) = match rest {
                [] => (None, None),
                [a] if Path::new(a).is_dir() => (None, Some(*a)),
                [id] => (Some(*id), None),
                [id, dir] => (Some(*id), Some(*dir)),
                _ => anyhow::bail!("usage: cm-rs csp rollback [snapshot_id] [ac_root]"),
            };
            let r = root(ac_arg.as_ref())?;
            let id = match snap_arg {
                Some(id) => id.to_owned(),
                None => doctor::list_csp_backups(&r)
                    .into_iter()
                    .next()
                    .map(|b| b.id)
                    .ok_or_else(|| anyhow::anyhow!("no CSP rollback snapshots available"))?,
            };
            let outcome = doctor::rollback_csp(&r, &id)?;
            let target = match (&outcome.restored_version, outcome.restored_build) {
                (Some(v), Some(b)) => format!("CSP {v} (b{b})"),
                (Some(v), None) => format!("CSP {v}"),
                (None, _) => "no CSP".into(),
            };
            println!(
                "rolled back to {target} ({} restored, {} removed, {} snapshot(s) applied)",
                outcome.files_restored, outcome.files_removed, outcome.snapshots_applied,
            );
        }
        ["online", "list", rest @ ..] => online_list(rest.first().map(|n| n.parse()).transpose()?.unwrap_or(30))?,
        ["online", "info", address] => online_info(address)?,
        ["online", "join", address, car, rest @ ..] => online_join(address, car, rest.first().copied().unwrap_or(""))?,
        ["uri", raw] => {
            let parsed = ac_core::uri::parse(raw)?;
            println!("{}", parsed.summary());
        }
        ["where"] => {
            println!("steam roots: {:?}", paths::steam_roots());
            println!("libraries:   {:?}", paths::steam_libraries());
            let r = paths::find_ac_root();
            println!("ac root:     {r:?}");
            if let Some(r) = r {
                println!("race.ini:    {:?}", paths::race_ini_path(&r));
                println!("compatdata:  {:?}", paths::compat_data_dir(&r));
                println!("proton:      {:?}", ac_core::launch::find_proton(&r));
                println!("steam-run:   {:?}", ac_core::launch::find_steam_run());
                println!("sdl2 dirs:   {:?}", paths::steam_sdl_lib_dirs());
                println!("settings:    {:?}", ac_core::settings::path());
            }
        }
        _ => println!("{USAGE}"),
    }
    Ok(())
}
