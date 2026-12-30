#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
if [ "$(wasm-bindgen --version)" != "wasm-bindgen 0.2.131" ]; then
  echo "Install wasm-bindgen-cli 0.2.131 before building the editor" >&2
  exit 1
fi
cargo build --locked -p rosetta-browser --target wasm32-unknown-unknown --profile browser
wasm-bindgen --target web --remove-name-section --no-typescript --out-name editor \
  --out-dir crates/web/assets/pkg "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/browser/rosetta_browser.wasm"
cargo build --release --locked -p rosetta
