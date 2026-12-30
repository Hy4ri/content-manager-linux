# Content Manager for Linux (`cm-rs`)

A native Linux Content Manager for Assetto Corsa, built in Rust with [GPUI](https://gpui.rs). It launches `acs.exe` through Proton with Steam runtime and Custom Shaders Patch (CSP) support, and works controller-first with inline button badges.

- **Drive and racing.** Quick Drive (Practice, Hotlap, Track Day, Race, Weekend, Drift, Drag, custom AI grids, 24h CSP time and WeatherFX, saved presets), Career, Special Events, replays, and a results history and Personal Bests leaderboard.
- **Content and mods.** Garage (`data.acd` pack/unpack, car setups), track and layout pickers with content health checks, an embedded Mod Browser, a `.zip`/`.7z`/`.rar`/`.ini` installer (cars, tracks, skins, PP filters, apps, weather, sounds), and Installed Mods and Python/Lua Apps managers.
- **Online.** Kunos lobby browser with extended info, booking, missing-content links, `acmanager://` invites, favourites, custom nicknames, saved filters, and password servers.
- **Setup and tools.** Game and CSP settings, Proton/CSP Doctor with online CSP install and rollback, Discord Rich Presence, update checks on launch, and a CLI.

![Quick Drive](docs/screenshots/quick-drive.png)

## Screenshots

| Online Server Browser | Garage |
| :---: | :---: |
| ![Online](docs/screenshots/online.png) | ![Cars](docs/screenshots/cars.png) |

| Track Layouts | Track Picker |
| :---: | :---: |
| ![Tracks](docs/screenshots/tracks.png) | ![Track Picker](docs/screenshots/track-picker.png) |

| Car Picker (gamepad friendly) | Car Setups |
| :---: | :---: |
| ![Picker](docs/screenshots/picker.png) | ![Car Setups](docs/screenshots/setups.png) |

| Replays | Personal Bests |
| :---: | :---: |
| ![Replays](docs/screenshots/replays.png) | ![Personal Bests](docs/screenshots/personal-bests.png) |

| Career Mode | Special Events |
| :---: | :---: |
| ![Career](docs/screenshots/career.png) | ![Special Events](docs/screenshots/special-events.png) |

| Custom Shaders Patch (CSP) Settings | Game Settings |
| :---: | :---: |
| ![CSP Settings](docs/screenshots/csp-settings.png) | ![Game Settings](docs/screenshots/game-settings.png) |

| Installed Mods | Python & Lua Apps |
| :---: | :---: |
| ![Installed Mods](docs/screenshots/installed-mods.png) | ![Apps](docs/screenshots/apps.png) |

---

## Download and install (Linux)

### Prerequisites
1. Enable Proton for Assetto Corsa in Steam and launch the game once so Steam creates the Proton prefix (`steamapps/compatdata/244210`).
2. `cm-rs` is tested with **CachyOS Proton 11 (`cachyos-11.0-20261005-slr`)**. Other Proton builds may work, though they have not been tested.

### 1. AppImage (recommended)
Download `cm-rs-v*-x86_64.AppImage` from [GitHub Releases](https://github.com/Hy4ri/content-manager-linux/releases/latest):

```sh
chmod +x cm-rs-v*-x86_64.AppImage
./cm-rs-v*-x86_64.AppImage
```

> **Ubuntu 24.04+.** FUSE2 is not installed by default. Either install it (`sudo apt install libfuse2t64`), run with `--appimage-extract-and-run`, or use the portable tarball below. If Ubuntu's AppArmor user-namespace restriction blocks the Chromium sandbox, `cm-rs` still opens normally and only disables the embedded Mod Browser until an AppArmor profile grants `userns,`.

### 2. Arch Linux (`pacman` / `PKGBUILD`)
Download `cm-rs-bin-*-x86_64.pkg.tar.zst` from [GitHub Releases](https://github.com/Hy4ri/content-manager-linux/releases/latest) and install with `pacman`:

```sh
sudo pacman -U cm-rs-bin-*-x86_64.pkg.tar.zst
```

Or build the package locally from the in-repo [`packaging/arch/PKGBUILD`](packaging/arch/PKGBUILD):

```sh
cd packaging/arch && makepkg -si
```

### 3. Portable tarball
Download `cm-rs-v*-linux-x86_64.tar.gz` from [GitHub Releases](https://github.com/Hy4ri/content-manager-linux/releases/latest), extract it, and run `./cm-rs`.

### 4. Nix / NixOS
```sh
# Run directly
nix run github:Hy4ri/content-manager-linux

# Or install into your profile
nix profile install github:Hy4ri/content-manager-linux
```

<details>
<summary><strong>Build from source (Nix / Debian / Ubuntu / Arch / Fedora)</strong></summary>

**Nix**:
```sh
nix develop path:. -c cargo run --release -p cm-app
```

**Debian / Ubuntu**:
```sh
sudo apt install build-essential pkg-config cmake ninja-build \
    libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev \
    libfontconfig-dev libfreetype-dev libvulkan-dev libssl-dev libzstd-dev
```

**Arch**:
```sh
sudo pacman -S base-devel cmake ninja pkgconf libxkbcommon-x11 wayland libxcb \
    fontconfig freetype2 vulkan-icd-loader openssl zstd
```

**Fedora**:
```sh
sudo dnf install gcc gcc-c++ cmake ninja-build pkgconf libxkbcommon-x11-devel \
    wayland-devel libxcb-devel fontconfig-devel freetype-devel \
    vulkan-loader-devel openssl-devel libzstd-devel
```

Build with Rust (1.100+):
```sh
cargo build --release -p cm-app
./target/release/cm-rs
```

</details>

---

## Proton and CSP notes

- **Launching.** Clicking **Go!** writes `race.ini` into your Proton prefix (`.../pfx/drive_c/users/steamuser/Documents/Assetto Corsa/cfg`) and runs `acs.exe` directly via Proton (Steam must be running).
- **Steam runtime (`steam-run`).** NixOS requires `steam-run`. When it is on `PATH`, `cm-rs` wraps Proton inside it and strips the app's own library paths so they do not leak into the game.
- **Gamepad input.** Assetto Corsa reads gamepads over XInput (`INPUT_METHOD=X360`). When `cm-rs` finds a valid `libSDL2-2.0.so.0` (from SteamLinuxRuntime or system libs), it exposes it to Wine and sets `PROTON_USE_SDL=1` and `PROTON_EMULATE_STEAMINPUT=1` (configurable in **Settings > App** or `[proton_input]` in `settings.toml`). `PROTON_DISABLE_HIDRAW` is set for Sony and Switch controllers unless already set in your environment. Explicit environment variables always take precedence. (`PROTON_USE_SDL` and `PROTON_EMULATE_STEAMINPUT` are supported by CachyOS Proton and GE-Proton; stock Valve Proton ignores them.)
- **CSP `dwrite` override.** When `dwrite.dll` is present in your Assetto Corsa folder, `cm-rs` appends `dwrite=n,b` to `WINEDLLOVERRIDES` while keeping any overrides you already set.
- **Proton and CSP Doctor.** Open **Settings > App** to check your Proton prefix, fonts, `dwrite.dll`, and `dbghelp.dll` setup, or fetch, install, and roll back CSP versions with backup snapshots.
- **CSP 0.2.11 on Proton 10/11.**
  - *`dbghelp` startup crash.* Wine's builtin `dbghelp` can fail with `Failed to patch Assetto Corsa`. `cm-rs` does not bundle a `dbghelp` shim, but if you place a local `dbghelp.dll` proxy (regular file, not a symlink) alongside `dbghelp_wine.dll` and `acs.publics.tsv` in `pfx/drive_c/windows/system32`, `cm-rs` detects it and appends `dbghelp=n,b` to `WINEDLLOVERRIDES`.
  - *Missing fonts.* CSP expects `Verdana` and `Segoe UI` in `pfx/drive_c/windows/Fonts`. If it exits with a missing-font error, install Microsoft Core Fonts into the prefix (e.g. `winetricks corefonts`) and copy any remaining TTFs from Assetto Corsa's `content/fonts` folder.

## Online

- **Servers** lists every server in the Kunos lobby with live ping. "Show only" filters (installed content, with drivers, free slots, no password, pickup only, extended info) and the sortable column headers (ping, server, track, drivers; press again to reverse) work on a controller; text search is keyboard-only (`/`). The last list is kept in `~/.cache/cm-rs/lobby.json`, so the tab opens at once while a fresh list downloads.
- Opening a server shows its track, session, conditions and cars with free slots, as cards or as a **Details** table with each car's power, torque, weight, power/weight, top speed and 0–100. Missing cars or tracks are marked, and Join stays disabled with the reason shown until the server can be joined.
- **Password servers.** Type the password on the server page. It stays in memory until `cm-rs` closes, is never saved to disk, and is cleared from `race.ini` when the session ends.
- **Favourites** (the ☆ on a row, or `X`), **Recent**, custom server nicknames, and saved filters are stored in `~/.config/cm-rs/online.toml`. **Add server** takes a `host:port` (the server's HTTP port) for servers that are not in the lobby.
- Steam must be running and signed in because servers identify drivers by their Steam account.
- After the game closes, `cm-rs` reads the game's log and says why a join failed (wrong password, no free slot, server unreachable, or the server's own reason).
- **Extended info, booking, and `acmanager://` links.** Servers advertising Content Manager extended info show extra details and download links for missing cars or tracks (clickable to open in the Mod Browser). Booking servers can be booked and cancelled from the server page during booking windows. Passing an `acmanager://` invite or mod link opens the target server or download in `cm-rs` (or forwards it to a running instance); encrypted `password=` links still prompt for the password manually.

---

## Config and CLI

Config lives in `~/.config/cm-rs/settings.toml` (AC root, Proton path, Discord RPC, and last Quick Drive session).

```sh
cm-rs where                                              # show detected Steam/AC/Proton paths
cm-rs list cars|tracks|events|apps|pbs [ac_root]         # list content, apps, or personal bests
cm-rs check [cars|tracks] [ac_root]                      # detect missing items in cars/tracks
cm-rs acd unpack <car>/data.acd                          # unpack car data.acd
cm-rs acd pack <car>/data                                # pack data/ back to data.acd
cm-rs install <mod.zip|7z|rar|ini> [ac_root]             # install cars, tracks, skins, PP filters, apps, weather, or sounds
cm-rs apps enable|disable <id> [ac_root]                 # toggle a Python or Lua app
cm-rs csp list|info|install|backups|rollback             # inspect, install, or roll back CSP
cm-rs online list [count]                                # busiest lobby servers with ping
cm-rs online info <host:http_port>                       # one server: session, cars, free slots
cm-rs online join <host:http_port> <car> [password]      # join with your Drive settings
cm-rs uri <acmanager://...>                              # parse an acmanager:// invite or mod link
```

---

## License

Licensed under the [MIT License](LICENSE).
