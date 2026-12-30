#!/usr/bin/env bash
# Assemble the portable release tarball: cm-rs binary + CEF runtime in one flat directory.
# Usage:
#   scripts/package-release.sh <tag> <binary-path> <cef-runtime-dir> <out-dir>
#   scripts/package-release.sh <tag> <out-dir>   # Nix fallback using ./result and .#cef-runtime
set -euo pipefail

work="$(mktemp -d "${TMPDIR:-/tmp}/cm-rs-stage.XXXXXX")"
trap 'chmod -R u+w "$work" 2>/dev/null || true; rm -rf "$work"' EXIT

if [ "$#" -eq 4 ]; then
  tag="$1"
  bin_path="$2"
  cef="$3"
  out="$4"
  use_nix=0
elif [ "$#" -eq 2 ]; then
  tag="$1"
  out="$2"
  use_nix=1
  nix build .#cef-runtime --out-link "$work/cef-runtime-link"
  cef="$(readlink -f "$work/cef-runtime-link")"
  bin_path="result/bin/.cm-rs-wrapped"
else
  echo "Usage: $0 <tag> <binary-path> <cef-runtime-dir> <out-dir> | $0 <tag> <out-dir>" >&2
  exit 2
fi

name="cm-rs-${tag}-linux-x86_64"
stage="$work/${name}"
mkdir -p "$stage" "$out"

cp -L "$bin_path" "$stage/cm-rs"
chmod 0755 "$stage/cm-rs"

for f in libcef.so libEGL.so libGLESv2.so libvk_swiftshader.so vk_swiftshader_icd.json \
         chrome_100_percent.pak chrome_200_percent.pak resources.pak icudtl.dat \
         v8_context_snapshot.bin; do
  cp -L "$cef/$f" "$stage/$f"
done
cp -rL "$cef/locales" "$stage/locales"
chmod -R u+w "$stage"

if [ "$use_nix" -eq 0 ]; then
  # Bundle libxkbcommon, libxkbcommon-x11, and its libxcb-xkb transitive dep so
  # minimal Wayland/Ubuntu installs don't miss them.
  bundled_libs=(libxkbcommon.so.0 libxkbcommon-x11.so.0 libxcb-xkb.so.1)
  for lib in "${bundled_libs[@]}"; do
    resolved="$(ldd "$bin_path" | awk -v l="$lib" '$1 == l && $3 != "" { print $3; exit }')"
    if [ -z "$resolved" ] || [ ! -f "$resolved" ]; then
      echo "error: required shared library not found via ldd: $lib" >&2
      exit 1
    fi
    cp -L "$resolved" "$stage/$lib"
  done
  chmod -R u+w "$stage"
  patchelf \
    --set-interpreter /lib64/ld-linux-x86-64.so.2 \
    --set-rpath '$ORIGIN' "$stage/cm-rs"
  for lib in "${bundled_libs[@]}"; do
    patchelf --set-rpath '$ORIGIN' "$stage/$lib"
  done
else
  # Drop every /nix/store reference; the consumer (flake or distro) supplies libs.
  nix shell nixpkgs#patchelf -c patchelf \
    --set-interpreter /lib64/ld-linux-x86-64.so.2 \
    --set-rpath '$ORIGIN' "$stage/cm-rs"
fi

tar -czf "$out/${name}.tar.gz" -C "$work" "$name"
echo "wrote $out/${name}.tar.gz"
