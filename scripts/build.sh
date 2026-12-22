#!/usr/bin/env bash
set -euo pipefail
# shellcheck source=/dev/null  # reason: cargo env file is optional and may not exist
source "$HOME/.cargo/env" 2>/dev/null || true
cargo build --target wasm32-unknown-unknown --release
echo "Build complete."
