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

url="${HUSH_DEV_URL:-http://127.0.0.1:1420}"
log="${TMPDIR:-/tmp}/hush-dev.log"
# The commit the server this script started was started on, and its process. A server
# left running across a branch switch kept serving modules of the old checkout: checks
# failed twice for code that was fine (#306/#307 retro). Restart it when HEAD moved.
state="${TMPDIR:-/tmp}/hush-dev.state"
head="$(git rev-parse HEAD 2>/dev/null)"
# The same goes for a file under src/ edited since the server started, without a commit:
# Vite then serves the edited module under a new address to the app, and a check that
# imports it by its plain path gets a second copy, with its own state. A check that calls
# a function of the app through such an import then talks to nothing (#322 retro).
if [ -z "${HUSH_DEV_URL:-}" ] && [ -f "$state" ] && curl -sf -o /dev/null "$url"; then
  read -r started_head pid <"$state"
  edited="$(find src -newer "$state" -type f -print -quit 2>/dev/null)"
  if [ "$started_head" != "$head" ] || [ -n "$edited" ]; then
    if [ "$started_head" != "$head" ]; then
      echo "== the dev server was started on ${started_head:0:7}, HEAD is ${head:0:7}: restarting it"
    else
      echo "== $edited changed since the dev server started: restarting it"
    fi
    kill "$pid" 2>/dev/null
    pkill -f "vite dev --port 1420" 2>/dev/null
    for _ in $(seq 20); do curl -sf -o /dev/null "$url" || break; sleep 0.5; done
  fi
fi
if ! curl -sf -o /dev/null "$url"; then
  echo "== no dev server at $url: starting one (log: $log)"
  nohup npx vite dev --port 1420 >"$log" 2>&1 &
  echo "$head $!" >"$state"
  for _ in $(seq 60); do
    curl -sf -o /dev/null "$url" && break
    sleep 1
  done
  curl -sf -o /dev/null "$url" || { echo "the dev server did not start; see $log" >&2; exit 2; }
fi

NODE_PATH="$(npm root -g)"
export NODE_PATH

# A check that waits for something that never comes (a promise the page never settles,
# say) would hang the session: none prints anything until it ends. Five minutes is three
# times the slowest check.
limit="${HUSH_CHECK_TIMEOUT:-300}"
run() {
  timeout "$limit" node "$check" "$@"
  local code=$?
  [ "$code" -eq 124 ] && echo "== $name did not finish within $limit s and was stopped." >&2
  return "$code"
}

run "$@" && exit 0
echo
echo "== $name failed. Running it once more: Vite may have reloaded the page under it."
run "$@" && { echo "== $name passed on the second run."; exit 0; }
echo "== $name failed twice." >&2
exit 1
