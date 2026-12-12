#!/usr/bin/env bash
# DXMod-Setup-<version>.exe — the DoryX installer (docs\notes\installer-design.md, part B).
#   1. the installer window: app\dist-installer (npm run build:installer);
#   2. the release DXMod-Setup.exe (cargo, feature custom-protocol: the window is embedded);
#   3. the payload: a zip of dist-release\DXMod\ (made by tools\package-release.sh, part A) appended
#      to the exe by dxmod-setup-pack, which reads it back the way the installer will.
# The source archive DXMod-<version>-src.zip (package-release.sh) is published next to the setup.
# The version is the one of DXMod: app\src-tauri\tauri.conf.json.
# Usage: bash tools/package-setup.sh
# Env (all optional): CARGO_TARGET_DIR — cargo's build folder (default target\);
#   DXMOD_SETUP_DIST — the folder to pack instead of dist-release\DXMod (checks with a fake payload);
#   DXMOD_SETUP_OUT — the result instead of dist-release\DXMod-Setup-<version>.exe.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

VERSION=$(node -p "require('./app/src-tauri/tauri.conf.json').version" 2>/dev/null || true)
if [ -z "$VERSION" ] || [ "$VERSION" = "undefined" ]; then
  echo "package-setup: no version in app/src-tauri/tauri.conf.json" >&2
  exit 1
fi
DIST="${DXMOD_SETUP_DIST:-dist-release/DXMod}"
OUT="${DXMOD_SETUP_OUT:-dist-release/DXMod-Setup-$VERSION.exe}"
if [ ! -f "$DIST/DXMod.exe" ]; then
  echo "package-setup: there is no $DIST/DXMod.exe yet." >&2
  echo "  The release folder is made by tools/package-release.sh (installer part A); run it first." >&2
  exit 2
fi

echo "== 1/3 the installer window (app/dist-installer)"
(cd app && ../tools/dev.cmd npm run build:installer)
[ -f app/dist-installer/installer.html ] || { echo "package-setup: app/dist-installer/installer.html was not built" >&2; exit 1; }

echo "== 2/3 DXMod-Setup.exe (release)"
tools/dev.cmd cargo build -p dxmod-setup --release --features custom-protocol --bins
TARGET="${CARGO_TARGET_DIR:-target}"
SETUP="$TARGET/release/DXMod-Setup.exe"
PACK="$TARGET/release/dxmod-setup-pack.exe"
[ -f "$SETUP" ] && [ -f "$PACK" ] || { echo "package-setup: $SETUP or $PACK is missing" >&2; exit 1; }
echo "   DXMod-Setup.exe without the payload: $(stat -c %s "$SETUP") bytes"

echo "== 3/3 payload: $DIST -> $OUT (DXMod $VERSION)"
mkdir -p "$(dirname "$OUT")"
"$PACK" "$SETUP" "$DIST" "$VERSION" "$OUT"
echo "done: $OUT ($(stat -c %s "$OUT") bytes)"
# GPL-3.0 section 6: the source of this version is published together with the setup.
SRC_ZIP="$(dirname "$OUT")/DXMod-$VERSION-src.zip"
if [ -f "$SRC_ZIP" ]; then
  echo "publish together with: $SRC_ZIP ($(stat -c %s "$SRC_ZIP") bytes)"
else
  echo "WARNING: $SRC_ZIP is missing (tools/package-release.sh makes it); THIRD-PARTY.txt promises it next to the setup." >&2
fi
