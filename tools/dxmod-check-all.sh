#!/usr/bin/env bash
# The whole check (lead, 03.12.2026): every crate's tests, clippy, tsc, then every UI QA script against the mock
# (one after another — cargo and the browser never run together). Results: $OUT (one line per check).
# Usage: bash tools/dxmod-check-all.sh <out-file>
set -u
ROOT="D:/DORYX-ModManager"
OUT="${1:-$ROOT/target/check-all.txt}"
cd "$ROOT" || exit 1
: > "$OUT"
log() { echo "$*" | tee -a "$OUT"; }

log "== $(date '+%F %T') start"
touch crates/*/src/lib.rs app/src-tauri/build.rs app/src-tauri/src/lib.rs 2>/dev/null
unset CARGO_TARGET_DIR
# DXMod refuses writes while the game, MO2 or Pandora run, so many app tests fail then — say so up front.
busy=$(tasklist 2>/dev/null | grep -ioE "skse64_loader\.exe|SkyrimSE\.exe|ModOrganizer\.exe|Pandora[^ ]*\.exe" | sort -u | tr '\n' ' ')
[ -n "$busy" ] && log "WARNING running now: $busy— app tests that write to a build will fail"
# --no-fail-fast: one failing crate must not hide the other crates' results.
tools/dev.cmd cargo test --workspace --no-fail-fast > "$OUT.cargo.log" 2>&1
log "cargo test --workspace exit $?"
grep -E "^test result|FAILED|panicked" "$OUT.cargo.log" | sed 's/^/  /' >> "$OUT"
log "  total: $(grep -E '^test result' "$OUT.cargo.log" | awk '{p+=$4; f+=$6} END {print p" passed, "f" failed"}')"
tools/dev.cmd cargo clippy --workspace --all-targets -- -D warnings > "$OUT.clippy.log" 2>&1
log "clippy exit $? ($(grep -cE '^(warning|error)' "$OUT.clippy.log") warnings/errors)"
(cd app && ../tools/dev.cmd npx tsc --noEmit -p . > "$OUT.tsc.log" 2>&1)
log "tsc exit $? ($(grep -c 'error TS' "$OUT.tsc.log") errors)"

# The mock dev server for the UI checks.
started_vite=0
if ! curl -s -o /dev/null http://127.0.0.1:1421/; then
  (cd app && ../tools/dev.cmd npx vite --host 127.0.0.1 --port 1421 --strictPort > "$OUT.vite.log" 2>&1 &)
  for i in $(seq 1 30); do curl -s -o /dev/null http://127.0.0.1:1421/ && break; sleep 1; done
  started_vite=1
fi
export NODE_PATH=D:/DORYX-UI-QA/node_modules
export DXMOD_PLAYWRIGHT_MODULE=D:/DORYX-UI-QA/node_modules/playwright
# These drive the real DXMod window over CDP or need a fixture build and arguments — run by hand, not here.
LIVE_ONLY="dxmod-qa.cjs dxmod-qa2.cjs dxmod-qa3.cjs dxmod-qa4.cjs dxmod-qa-max.cjs dxmod-qa-install.cjs dxmod-qa-nexus.cjs"
for f in $(ls tools/dxmod-qa*.cjs | sort -V); do
  case " $LIVE_ONLY " in *" $(basename "$f") "*) log "SKIP $f (needs the real DXMod window / arguments)"; continue ;; esac
  # The setup window has its own entry and server (below).
  [ "$(basename "$f")" = "dxmod-qa-installer.cjs" ] && continue
  start=$(date +%s)
  res=$(timeout 900 node "$f" 2>&1)
  code=$?
  secs=$(( $(date +%s) - start ))
  if [ $code -eq 0 ] && ! echo "$res" | grep -q '"ok": false'; then
    log "PASS $f (${secs}s)"
  else
    reason=$(echo "$res" | grep -E '"failure"|Error|error' | head -2 | cut -c1-400 | tr '\n' ' ')
    log "FAIL $f (exit $code, ${secs}s) $reason"
    echo "$res" > "$OUT.$(basename "$f").log"
  fi
done
# The DXMod-Setup window (its own vite entry on 1432).
(cd app && ../tools/dev.cmd npx vite --config vite.installer.config.ts --host 127.0.0.1 --port 1432 --strictPort > "$OUT.vite-installer.log" 2>&1 &)
for i in $(seq 1 30); do curl -s -o /dev/null http://127.0.0.1:1432/installer.html && break; sleep 1; done
start=$(date +%s)
res=$(DXMOD_QA_URL=http://127.0.0.1:1432/installer.html timeout 900 node tools/dxmod-qa-installer.cjs 2>&1)
code=$?
secs=$(( $(date +%s) - start ))
if [ $code -eq 0 ] && ! echo "$res" | grep -q '"ok": false'; then log "PASS tools/dxmod-qa-installer.cjs (${secs}s)"
else log "FAIL tools/dxmod-qa-installer.cjs (exit $code, ${secs}s) $(echo "$res" | grep -E '"failure"' | head -1 | cut -c1-300)"; echo "$res" > "$OUT.dxmod-qa-installer.cjs.log"; fi
for pid in $(netstat -ano | grep -E "127\.0\.0\.1:1432 .*LISTENING" | awk '{print $NF}' | sort -u); do taskkill //PID "$pid" //T //F > /dev/null 2>&1; done
git restore design/screenshots 2>/dev/null
rm -f design/screenshots/*/failed.png 2>/dev/null
# Stop the mock server only if this script started it (by the port's owner process).
if [ $started_vite -eq 1 ]; then
  for pid in $(netstat -ano | grep -E "127\.0\.0\.1:1421 .*LISTENING" | awk '{print $NF}' | sort -u); do
    taskkill //PID "$pid" //T //F > /dev/null 2>&1
  done
fi
log "== $(date '+%F %T') done"
