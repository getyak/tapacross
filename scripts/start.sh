#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
for tool in cargo node whisper-server; do command -v "$tool" >/dev/null || { echo "Missing $tool" >&2; exit 1; }; done
test -f "$HOME/.local/share/iphone-use/runtime/forward/screen-stream.mjs" || { echo "Start iPhone Use with live preview first" >&2; exit 1; }
cargo build --locked --release
scripts/model.sh
scripts/speech.sh >/dev/null 2>&1 &
speech=$!
trap 'kill "$speech" 2>/dev/null || true' EXIT
trap 'exit 130' INT TERM
while ! curl --noproxy '*' -sf --max-time 1 http://127.0.0.1:18281/ >/dev/null; do
    kill -0 "$speech" || { echo 'Speech server failed to start' >&2; exit 1; }
    sleep 0.25
done
kill -0 "$speech" || exit 1
target/release/velotap serve
