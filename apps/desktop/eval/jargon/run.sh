#!/bin/bash
# Usage: [CASES=file.json] [OUT_DIR=dir] run.sh CHECKOUT_APPS_DESKTOP LABEL [WORK_DIR]
# CASES defaults to cases.json beside this script; OUT_DIR defaults to runs/LABEL (phrasing.py sets both).
# Builds the harness against CHECKOUT's production jargon-compose/jargon-local-endpoint (own target
# dir per label), launches the installed bundled Qwen3 4B llama-server on 127.0.0.1 with the app
# worker's flags, runs cases.json into runs/LABEL/, then stops the server.
set -euo pipefail
CHECKOUT=$(cd "$1" && pwd); LABEL=$2
HERE=$(cd "$(dirname "$0")" && pwd)
WORK=${3:-${TMPDIR:-/tmp}/jargonize-eval}
STAGE=$WORK/stage-$LABEL; mkdir -p "$STAGE/src"
sed "s#@CHECKOUT@#$CHECKOUT#g" "$HERE/harness/Cargo.toml.in" > "$STAGE/Cargo.toml"
cp "$HERE/harness/src/main.rs" "$STAGE/src/main.rs"
[ -f "$STAGE/Cargo.lock" ] || cp "$HERE/harness/Cargo.lock.seed" "$STAGE/Cargo.lock"
export CARGO_TARGET_DIR=$WORK/target-$LABEL
cargo build --release --manifest-path "$STAGE/Cargo.toml" 2>&1 | tail -5
BIN=$CARGO_TARGET_DIR/release/jargon-jargonize-eval

ROOT="$HOME/Library/Application Support/com.jargon.desktop/speech/rewriting/qwen3-4b-instruct2507-q4km-v1"
ALIAS=qwen3-4b-instruct2507-q4km-v1
PORT=$(python3 -I -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1])')
env -i "$ROOT/runtime/llama-server" -m "$ROOT/model.gguf" --alias $ALIAS --host 127.0.0.1 --port "$PORT" \
  --ctx-size 8192 --parallel 1 --jinja --no-context-shift --no-webui --no-warmup --log-disable --cors-origins "" \
  >/dev/null 2>&1 &
SERVER=$!
trap 'kill $SERVER 2>/dev/null || true; wait $SERVER 2>/dev/null || true' EXIT
for i in $(seq 1 120); do
  curl -sf "http://127.0.0.1:$PORT/health" >/dev/null 2>&1 && break
  kill -0 $SERVER 2>/dev/null || { echo "llama-server exited early" >&2; exit 1; }
  sleep 1
done
curl -sf "http://127.0.0.1:$PORT/health" >/dev/null || { echo "llama-server not healthy" >&2; exit 1; }
echo "server pid $SERVER port $PORT"
OUT=${OUT_DIR:-$HERE/runs/$LABEL}; mkdir -p "$OUT"
git -C "$CHECKOUT" rev-parse HEAD > "$OUT/checkout-head.txt" 2>/dev/null || true
"$BIN" "http://127.0.0.1:$PORT" $ALIAS "${CASES:-$HERE/cases.json}" "$OUT"
echo "done: $OUT/results.json"
