#!/usr/bin/env bash
# Runs one browser check (scripts/check-<name>.cjs) against the Vite dev server:
#
#   bash scripts/browser-check.sh settings [arguments of the check]
#
# Starts the dev server when none answers, and sets NODE_PATH for Playwright.
# A check that fails is run once more: on a server that just started, or whose
# checkout just changed branch, Vite finds new dependencies during the run and
# reloads the page under the check. A check that fails twice has really failed.
set -uo pipefail

cd "$(dirname "$0")/.."

name="${1:?usage: bash scripts/browser-check.sh <name> [arguments]}"
shift
check="scripts/check-$name.cjs"
[ -f "$check" ] || { echo "no $check; checks: $(ls scripts/check-*.cjs | sed 's|scripts/check-||; s|\.cjs||' | tr '\n' ' ')" >&2; exit 2; }

url="${HUSH_DEV_URL:-http://localhost:1420}"
if ! curl -sf -o /dev/null "$url"; then
  log="${TMPDIR:-/tmp}/hush-dev.log"
  echo "== no dev server at $url: starting one (log: $log)"
  nohup npx vite dev --port 1420 >"$log" 2>&1 &
  for _ in $(seq 60); do
    curl -sf -o /dev/null "$url" && break
    sleep 1
  done
  curl -sf -o /dev/null "$url" || { echo "the dev server did not start; see $log" >&2; exit 2; }
fi

NODE_PATH="$(npm root -g)"
export NODE_PATH

node "$check" "$@" && exit 0
echo
echo "== $name failed. Running it once more: Vite may have reloaded the page under it."
node "$check" "$@" && { echo "== $name passed on the second run."; exit 0; }
echo "== $name failed twice." >&2
exit 1
