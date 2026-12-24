#!/bin/bash
# Builds the try-it page: web/dist/try/index.html, one file with the engine and a few made-up companies inside.
#   crates/wasm/build.sh <folder of practice companies> <company> [<company> ...]
# `company=Book one,Book two` takes only the workbooks whose names start so. Each search runs in one browser thread:
# choose lists that are done within about a minute and a half.
# Only db.sqlite, books/ and company.toml of each company are read, never exam/. Nothing built is kept in git.
set -euo pipefail
[ $# -ge 2 ] || { sed -n 2,6p "$0"; exit 2; }
here=$(cd "$(dirname "$0")/../.." && pwd)
from=$(cd "$1" && pwd); shift
target=${CARGO_TARGET_DIR:-$here/target}
cd "$here"
# Every browser since 2023 has the wide instructions; they take a fifth off the search.
export CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="-C target-feature=+simd128"
cargo build -p wasm --lib --profile page --target wasm32-unknown-unknown ${JOBS:+-j $JOBS}
mkdir -p web/dist/try
python3 crates/wasm/samples.py "$from" web/dist/try/samples.bin "$@"
[ -d web/node_modules ] || (cd web && npm ci)
cd web && npx tsc --noEmit
WASM=$target/wasm32-unknown-unknown/page/wasm.wasm SAMPLES=dist/try/samples.bin node build.mjs try
rm -f dist/try/samples.bin
