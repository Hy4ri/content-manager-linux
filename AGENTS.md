# AGENTS.md

Guidance for AI coding agents working on `cm-rs`.

## Rules

- **Do not write test files.** Do not author new unit test files, integration test files under `tests/`, or `#[test]` modules. Verify changes via real builds (`cargo build`), clippy (`cargo clippy`), and UI execution/headless screenshots.
- **Do not commit or push** without explicit user instruction.
- **Keep dependency pins intact.** `gpui` and `gpui_platform` are pinned to `=0.3.0` (pre-1.0 churn). `cef` and `cef-dll-sys` stay pinned to `=151.3.0` to match the Nix CEF runtime. (`xattr` is now `1.6.1` with `libc 0.2.192`, so the old `libc 0.2.189` / `xattr 0.2.3` pin is no longer needed.)
- **Provenance & legal boundaries.** AC formats/logic follow AcTools (MS-PL). Do not port closed license checks, private API keys, or `AcManager.Internal` endpoints.

## Project Overview

`cm-rs` is a native Rust + GPUI 0.3.0 (`gpui_platform` + `wgpu`) rewrite of Assetto Corsa's Content Manager for Linux (and Windows). Requires Rust 1.100+ (`flake.nix` uses `rustPackages_1_100`). On Linux, it launches `acs.exe` through Proton (using `steam-run` on NixOS).

### Layout

- `crates/ac-core`: Core AC domain logic and file formats (no UI). Handles `data.acd`, AC INIs, lenient `ui_*.json`, Steam/Proton paths, content scanning, `race.ini`, mod installer, and settings.
- `crates/cm-app`: GPUI desktop application and CLI tool (`cm-rs`).
- `packaging/`: Flake packaging, desktop entry, and icon.

## Dev Environment & Build

The development shell is managed via Nix Flake (`flake.nix`). GPUI dlopens Vulkan, libglvnd/EGL, Wayland, and fontconfig from `LD_LIBRARY_PATH` (ahead of CEF's runtime), so the GUI must run inside `nix develop`. `gpui_renderer_wgpu 0.3.0` initializes `Backends::VULKAN | Backends::GL` and prefers Vulkan; it ignores `WGPU_BACKEND`, so testing OpenGL/EGL fallback requires hiding Vulkan ICDs (e.g. `VK_ICD_FILENAMES=/dev/null VK_DRIVER_FILES=/dev/null`, with Mesa EGL via `__EGL_VENDOR_LIBRARY_FILENAMES`).

> **Note on Disk Space:** The root `/` partition is constrained. Always place temporary artifacts and build outputs on `/home/m57`:

```bash
export TMPDIR=/home/m57/tmp
export CARGO_TARGET_DIR=/home/m57/tmp/cm-rs-target
```

### Common Commands

```bash
# Build release binary
nix develop path:. -c env CARGO_TARGET_DIR=/home/m57/tmp/cm-rs-target cargo build --release -p cm-app

# Lint / Clippy
nix develop path:. -c env CARGO_TARGET_DIR=/home/m57/tmp/cm-rs-target cargo clippy --release -p cm-app -p ac-core

# Dev build with opt-in GPUI element inspector (Ctrl+Shift+I / secondary-shift-i)
nix develop path:. -c env CARGO_TARGET_DIR=/home/m57/tmp/cm-rs-target cargo run -p cm-app --features inspector

# Run GUI in background
nix develop path:. -c sh -c 'nohup /home/m57/tmp/cm-rs-target/release/cm-rs > "$TMPDIR/cm-rs.log" 2>&1 &'

# CLI verification commands
cargo run -p cm-app -- where
cargo run -p cm-app -- list cars
```

## Headless Testing & Verification (Headless Sway)

Instead of writing test files or unit tests, test changes visually and functionally using a private **headless Sway** session. This verifies GPUI rendering and startup without disrupting the host desktop.

### Running a Headless Sway Test

Ensure the release binary is built, then invoke the headless screenshot runner:

```bash
nix develop path:. -c nix shell nixpkgs#sway nixpkgs#grim -c \
  scripts/headless-shot.sh /home/m57/tmp/cm-rs-target/release/cm-rs "$TMPDIR/test-shot.png"
```

### Verification Flow

1. **Startup & Crash Detection:** `scripts/headless-shot.sh` automatically captures startup errors/panics from the app log (note: `SURFACE_LOST_KHR` on compositor exit is expected teardown noise).
2. **Visual Inspection:** Inspect `$TMPDIR/test-shot.png` for layout regressions, text clipping, missing widgets, or styling issues.
3. **Testing Specific Pages:** Synthetic `swaymsg` clicks do not reliably reach GPUI widgets. To test specific pages (e.g., Cars, Tracks, Settings), introduce a temporary start-page environment switch (e.g., `CMRS_PAGE`) during build/verification, take the screenshot, and revert the switch before finalizing.

## UI & GPUI Conventions

- **Images:** Always render via `widgets::picture(path, height)` with width constrained by the parent. Never use `img(..).size_full()` (causes vertical clipping).
- **Keybindings:** In GPUI 0.3.0, `KeyBinding::new` rejects `secondary-` modifiers at runtime and panics. Use `KeyBinding::load` for `secondary-` shortcuts (see `main.rs` and `text_input.rs`).
- **Text Truncation:** List rows require explicit pixel widths for text truncation (e.g., `two_lines(title, sub, Some(row_text_w(..)))`). Use `.overflow_hidden().whitespace_nowrap().text_ellipsis_middle()` for filesystem paths so the trailing filename stays readable.
- **Equal-height rows:** Use explicit `.items_stretch()` on horizontal `.flex()` card rows.
- **Accessibility:** Shared widgets (`button_pad`, `primary_button_pad`, `chip`), `TextInput`, and the root container attach AccessKit `Role` and `aria_label` metadata for Linux AT-SPI2.
- **Input Fields:** Input widgets inside rows use `grow_input(entity)`.
- **Primary Actions:** Keep primary action buttons permanently visible (e.g., the pinned Quick Drive "Go!" footer).
- **Visual Verification:** UI changes should be verified visually via headless Sway (`scripts/headless-shot.sh`) to inspect for clipping, overlapping, or layout regressions.
