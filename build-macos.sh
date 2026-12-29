#!/usr/bin/env bash
set -euo pipefail

echo "=== ComicHut v80 macOS Builder ==="
if ! command -v cargo >/dev/null 2>&1; then
  echo "Rust not found. Install it from https://rustup.rs and re-run."
  exit 1
fi
if command -v brew >/dev/null 2>&1; then
  echo "Ensuring dav1d, mpv, and pkg-config are installed..."
  brew install dav1d mpv pkg-config || true
fi

cargo build --release
echo "Built: target/release/comichut"
echo "Run directly with: ./target/release/comichut"
