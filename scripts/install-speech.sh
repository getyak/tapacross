#!/bin/sh
set -eu
root="$HOME/.cache/sidehand"
mkdir -p "$root"
base="https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/2365baeacb507f821a0c8120fcee3d484dba7a07"
verify() { printf '%s  %s\n' "$1" "$2" | shasum -a 256 -c -; }
fetch() {
    if test -f "$root/$1" && verify "$2" "$root/$1"; then return;fi
    curl -fSL --retry 3 -C - -o "$root/$1.part" "$base/$1"
    verify "$2" "$root/$1.part"
    mv "$root/$1.part" "$root/$1"
}
fetch model.int8.onnx c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51
fetch tokens.txt f449eb28dc567533d7fa59be34e2abca8784f771850c78a47fb731a31429a1dc
if ! test -x "$root/asr/bin/python";then uv venv --python 3.10 "$root/asr";fi
uv pip install --python "$root/asr/bin/python" sherpa-onnx==2.0.4 numpy==2.2.6
"$root/asr/bin/python" "$(dirname "$0")/sensevoice.py" --test
touch "$root/asr/ready"
