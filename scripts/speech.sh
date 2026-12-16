#!/bin/sh
set -eu
root="$HOME/.cache/sidehand"
if test "${SIDEHAND_ASR:-auto}" != "whisper" && test -f "$root/asr/ready" && test -x "$root/asr/bin/python" && test -s "$root/model.int8.onnx";then
    exec "$root/asr/bin/python" -B "$(dirname "$0")/sensevoice.py"
fi
model="${HOME}/.cache/velotap/ggml-tiny.bin"
test -s "$model" || { echo "Run scripts/model.sh first" >&2; exit 1; }
exec whisper-server --host 127.0.0.1 --port 18281 -m "$model" -l "${SIDEHAND_ASR_LANGUAGE:-auto}" -bo 1 -bs 1 -nf -t 4
