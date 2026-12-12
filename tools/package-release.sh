#!/usr/bin/env bash
# DXMod release folder (installer stage, part A): builds the window and the release exe WITHOUT
# the `qa` feature, lays out a clean dist-release/DXMod/ and checks what is in it.
#
#   DXMod.exe          doryx-app.exe of `cargo build --release` with tauri/custom-protocol
#                      (what `tauri build --no-bundle` does: the window comes from the exe)
#   usvfs\             the 4 usvfs 0.5.6.1 files (vendor\usvfs\0.5.6.1, GPL-3.0)
#   doryx-launch.exe   helper for programs inside mods\
#   doryx-unrar.exe    RAR helper (UnRAR library; DXMod.exe has no UnRAR code)
#   LICENSE            GPL-3.0
#   THIRD-PARTY.txt    tools/third-party.py: crates, npm packages of the window, usvfs and the
#                      libraries inside it, with the licence texts and copyright notices
#
# Next to the folder: DXMod-<version>-src.zip, the source of this version (GPL-3.0 section 6),
# `git archive HEAD` without vendor\, design\ (screenshots, briefs) and the owner-build evidence
# of tools\*-live\ (snapshots, logs); it is published together with the setup.
#
# Usage: bash tools/package-release.sh [dist-folder]   (default <repo>/dist-release/DXMod)
# Cargo's target folder: $CARGO_TARGET_DIR, else <repo>/target. Needs app/node_modules (npm ci).
# The dist folder is rebuilt from scratch every time: a dxmod-data\ left by a test run of the
# packed DXMod.exe (settings, WebView2 cache) never gets into the release.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIST="${1:-$ROOT/dist-release/DXMod}"
TARGET="${CARGO_TARGET_DIR:-$ROOT/target}"
DEV="$ROOT/tools/dev.cmd"
WORK="$TARGET/package-release"
USVFS_FILES="usvfs_x64.dll usvfs_x86.dll usvfs_proxy_x64.exe usvfs_proxy_x86.exe"
PYTHON="${PYTHON:-python}"

die() { echo "package-release: $*" >&2; exit 1; }
step() { echo "== $*"; }

# A QA build honours test overrides (loopback Nexus, another credential target): never packed.
# The feature is never passed here, and without this variable doryx-nexus refuses to compile a
# release build with it (compile_error!), whoever asks for the feature.
if [ -n "${DXMOD_ALLOW_QA_RELEASE:-}" ]; then
  echo "package-release: DXMOD_ALLOW_QA_RELEASE is ignored for a release package"
  unset DXMOD_ALLOW_QA_RELEASE
fi

[ -d "$ROOT/app/node_modules" ] || die "app/node_modules is missing: run 'tools/dev.cmd npm ci' in app first"
[ -f "$ROOT/LICENSE" ] || die "LICENSE is missing"
[ -f "$ROOT/ASSETS-LICENSE.txt" ] || die "ASSETS-LICENSE.txt is missing"
"$PYTHON" -I -c "import sys; sys.exit(sys.version_info < (3, 8))" || die "python 3.8+ is needed for tools/third-party.py (set PYTHON)"
VERSION=$(cd "$ROOT" && node -p "require('./app/src-tauri/tauri.conf.json').version" 2>/dev/null || true)
[ -n "$VERSION" ] && [ "$VERSION" != "undefined" ] || die "no version in app/src-tauri/tauri.conf.json"
SRC_ZIP="$(dirname "$DIST")/DXMod-$VERSION-src.zip"
for f in $USVFS_FILES; do
  [ -f "$ROOT/vendor/usvfs/0.5.6.1/$f" ] || die "vendor/usvfs/0.5.6.1/$f is missing"
done

# Clean dist folder. Only a folder named DXMod is ever deleted, and never a git checkout.
case "$(basename "$DIST")" in
  DXMod) ;;
  *) die "the dist folder must be named DXMod: $DIST" ;;
esac
[ -e "$DIST/.git" ] && die "$DIST looks like a git checkout"
rm -rf "$DIST"
mkdir -p "$DIST/usvfs" "$WORK"

step "window: npm run build"
(cd "$ROOT/app" && "$DEV" npm run build) || die "npm run build failed"

step "helpers: doryx-launch, doryx-unrar (release)"
# The same build the build scripts nest (<target>\dxmod-helpers), here with its errors shown:
# static CRT, so the helpers start without the Visual C++ Redistributable.
CARGO_ENCODED_RUSTFLAGS="-Ctarget-feature=+crt-static" "$DEV" cargo build --release --locked --offline --manifest-path "$ROOT/Cargo.toml" \
  -p doryx-launch -p doryx-unrar --bins --target-dir "$TARGET/dxmod-helpers" || die "helper build failed"

step "DXMod.exe: cargo build --release -p doryx-app (custom protocol, no qa)"
"$DEV" cargo build --release --locked --offline --manifest-path "$ROOT/Cargo.toml" \
  -p doryx-app --features tauri/custom-protocol || die "release build failed"

step "UnRAR must not be linked into DXMod.exe"
"$DEV" cargo tree --locked --offline --manifest-path "$ROOT/Cargo.toml" -p doryx-app -e normal \
  --target x86_64-pc-windows-msvc --prefix none > "$WORK/tree.txt" || die "cargo tree failed"
if grep -qiE "^unrar" "$WORK/tree.txt"; then die "doryx-app depends on unrar"; fi

step "layout: $DIST"
cp "$TARGET/release/doryx-app.exe" "$DIST/DXMod.exe"
cp "$TARGET/dxmod-helpers/release/doryx-launch.exe" "$DIST/"
cp "$TARGET/dxmod-helpers/release/doryx-unrar.exe" "$DIST/"
for f in $USVFS_FILES; do cp "$ROOT/vendor/usvfs/0.5.6.1/$f" "$DIST/usvfs/"; done
cp "$ROOT/LICENSE" "$DIST/LICENSE"
cp "$ROOT/ASSETS-LICENSE.txt" "$DIST/ASSETS-LICENSE.txt"   # the DoryX art: not GPL (owner 12.12)

step "THIRD-PARTY.txt"
"$DEV" cargo metadata --format-version 1 --locked --offline --manifest-path "$ROOT/Cargo.toml" \
  --filter-platform x86_64-pc-windows-msvc > "$WORK/metadata.json" || die "cargo metadata failed"
"$PYTHON" -I "$ROOT/tools/third-party.py" "$WORK/metadata.json" "$ROOT" "$DIST/THIRD-PARTY.txt" "$VERSION" \
  || die "THIRD-PARTY.txt failed (see the warnings above: a licence text is missing)"

step "source: $(basename "$SRC_ZIP") (git archive HEAD)"
if [ -n "$(git -C "$ROOT" status --porcelain --untracked-files=no)" ]; then
  echo "  WARNING: the working tree has uncommitted changes; the archive is HEAD, the build is the working tree."
  echo "           Commit first for a release, so that the source matches the programs."
fi
rm -f "$SRC_ZIP"
git -C "$ROOT" archive --format=zip --prefix="DXMod-$VERSION-src/" -o "$SRC_ZIP" HEAD -- . \
  ':(exclude)vendor/usvfs/0.5.6.1' ':(exclude)design' \
  ':(exclude,glob)**/node_modules/**' ':(exclude,glob)**/target*/**' ':(exclude,glob)**/dist*/**' \
  ':(exclude)PROGRESS.md' ':(exclude)docs' ':(exclude)_refs' ':(exclude,glob)tools/*-live/**' ':(exclude)publish' \
  || die "git archive failed"
# PROGRESS.md, docs\ and the tools\*-live checks are the owner's working notes (paths and data of the owner's own
# build): not source code, never shipped. Before the GitHub publication the code and tests are cleaned of them too.
"$PYTHON" -I - "$SRC_ZIP" "DXMod-$VERSION-src/" <<'PY' || die "the source archive is not what it should be"
import re, sys, zipfile
path, prefix = sys.argv[1], sys.argv[2]
names = zipfile.ZipFile(path).namelist()
# vendor\usvfs\README.md (where usvfs 0.5.6.1 comes from) is kept; its binaries, the owner's notes and builds are not.
keep = {"vendor/", "vendor/usvfs/", "vendor/usvfs/README.md"}
bad = [n for n in names if not n.startswith(prefix)
       or (n[len(prefix):] not in keep
           and re.search(r"(^|/)(target[^/]*|dist[^/]*|node_modules|vendor|design|docs)/", n[len(prefix):]))
       or re.search(r"^tools/[^/]*-live/", n[len(prefix):])
       or n[len(prefix):] == "PROGRESS.md"]
need = ["Cargo.toml", "Cargo.lock", "LICENSE", "ASSETS-LICENSE.txt", "app/package.json", "app/package-lock.json", "installer/Cargo.toml",
        "tools/package-release.sh", "tools/third-party.py"]
missing = [n for n in need if prefix + n not in names]
if bad or missing:
    print("  unexpected:", bad[:10], "missing:", missing)
    sys.exit(1)
print(f"  {len(names)} entries")
PY

step "check the layout"
expected="ASSETS-LICENSE.txt
DXMod.exe
LICENSE
THIRD-PARTY.txt
doryx-launch.exe
doryx-unrar.exe
usvfs/usvfs_proxy_x64.exe
usvfs/usvfs_proxy_x86.exe
usvfs/usvfs_x64.dll
usvfs/usvfs_x86.dll"
actual="$(cd "$DIST" && find . -type f | sed 's#^\./##' | LC_ALL=C sort)"
if [ "$actual" != "$(echo "$expected" | LC_ALL=C sort)" ]; then
  echo "expected:"; echo "$expected" | LC_ALL=C sort
  echo "found:"; echo "$actual"
  die "unexpected files in $DIST"
fi
[ -z "$(cd "$DIST" && find . -iname '*.pdb' -o -iname 'doryx-probe.exe' -o -iname 'dxmod-data')" ] \
  || die "debug files, doryx-probe.exe or dxmod-data in $DIST"

step "no Visual C++ runtime imports"
# Every program must start on a clean Windows without the Visual C++ 2015-2022 Redistributable.
# The helpers are built with the static CRT: no VCRUNTIME*, MSVCP* nor api-ms-win-crt-* imports.
# The usvfs files are built with /MT upstream and pass the same check.
"$PYTHON" -I "$ROOT/tools/check-pe-imports.py" "$DIST/doryx-launch.exe" "$DIST/doryx-unrar.exe" \
  "$DIST"/usvfs/*.exe "$DIST"/usvfs/*.dll || die "a helper needs the Visual C++ runtime"
# DXMod.exe: tauri-build links the VC runtime statically, the Universal CRT stays dynamic
# (api-ms-win-crt-*: part of Windows 10 and later, so not a Redistributable dependency).
"$PYTHON" -I "$ROOT/tools/check-pe-imports.py" --allow-ucrt "$DIST/DXMod.exe" \
  || die "DXMod.exe needs the Visual C++ runtime"

step "sizes"
total=0
while IFS= read -r f; do
  size=$(stat -c %s "$DIST/$f")
  total=$((total + size))
  printf "  %12s  %s\n" "$size" "$f"
done <<< "$actual"
printf "  %12s  total (%s MB)\n" "$total" "$(awk "BEGIN { printf \"%.1f\", $total / 1048576 }")"
printf "  %12s  %s (next to the folder)\n" "$(stat -c %s "$SRC_ZIP")" "$(basename "$SRC_ZIP")"
echo "== done: $DIST"
