#!/usr/bin/env bash
# Prepares a fresh Linux cloud container (Claude Code on the web) to build and
# test Hush. Run once per container from the repo root:
#
#   bash scripts/cloud-setup.sh
#   source ~/.cache/hush-cloud/env     # in every new shell, before cargo
#
# Change this script when a step stops working. It is the only place the cloud
# recipe is kept.
set -euo pipefail

cd "$(dirname "$0")/.."

# Must match the ONNX Runtime API level of the `ort` features in
# src-tauri/Cargo.toml (`api-24` -> 1.24.x).
ORT_VERSION="1.24.4"
CACHE="$HOME/.cache/hush-cloud"
ORT_DIR="$CACHE/onnxruntime-$ORT_VERSION"

step() { printf '\n== %s\n' "$1"; }

step "System packages for the Tauri crate"
PACKAGES="libgtk-3-dev libwebkit2gtk-4.1-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev"
missing=""
for p in $PACKAGES; do
  dpkg -s "$p" >/dev/null 2>&1 || missing="$missing $p"
done
if [ -n "$missing" ]; then
  SUDO=""
  [ "$(id -u)" -eq 0 ] || SUDO="sudo"
  $SUDO apt-get update -qq
  # shellcheck disable=SC2086
  $SUDO apt-get install -y -qq --no-install-recommends $missing
else
  echo "already installed"
fi

step "ONNX Runtime $ORT_VERSION"
# ort-sys cannot download its own binaries here (cdn.pyke.io is blocked) and
# GitHub release downloads of other repositories return 404 through the
# session proxy. The PyPI wheel holds the same shared library.
if [ ! -f "$ORT_DIR/libonnxruntime.so.$ORT_VERSION" ]; then
  tmp="$(mktemp -d)"
  pip download "onnxruntime==$ORT_VERSION" --no-deps --only-binary=:all: \
    --platform manylinux_2_28_x86_64 --python-version 3.12 -d "$tmp" -q
  mkdir -p "$ORT_DIR"
  unzip -q -j -o "$tmp"/onnxruntime-*.whl "onnxruntime/capi/libonnxruntime.so.$ORT_VERSION" -d "$ORT_DIR"
  rm -rf "$tmp"
fi
# The linker asks for libonnxruntime.so; test binaries load libonnxruntime.so.1.
ln -sf "libonnxruntime.so.$ORT_VERSION" "$ORT_DIR/libonnxruntime.so"
ln -sf "libonnxruntime.so.$ORT_VERSION" "$ORT_DIR/libonnxruntime.so.1"
ls -l "$ORT_DIR"

step "Environment file"
# Without debug info: with it, target/debug grew to 54 GB and filled the disk (#318).
# Incremental files only help repeated builds of one binary, and are large too.
cat > "$CACHE/env" <<EOF
export CARGO_PROFILE_DEV_DEBUG=0
export CARGO_INCREMENTAL=0
export ORT_LIB_LOCATION="$ORT_DIR"
export ORT_PREFER_DYNAMIC_LINK=1
export LD_LIBRARY_PATH="$ORT_DIR\${LD_LIBRARY_PATH:+:\$LD_LIBRARY_PATH}"
EOF
cat "$CACHE/env"

step "Frontend"
# tauri.conf.json points frontendDist at ../build; cargo fails without the folder.
mkdir -p build
[ -d node_modules ] || npm ci --no-audit --no-fund

cat <<'EOF'

== Done. In every new shell:  source ~/.cache/hush-cloud/env

Frontend:  npm test | npm run check | npm run build
Backend:   (cd src-tauri && cargo test --no-fail-fast)
           The first debug build takes about 5 minutes, the suite about 3.
Browser:   bash scripts/browser-check.sh <name> [arguments]
           Starts the dev server if needed and runs scripts/check-<name>.cjs.
EOF
