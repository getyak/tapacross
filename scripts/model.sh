#!/bin/sh
set -eu
cache="$HOME/.cache/velotap"
mkdir -p "$cache"
model="$cache/ggml-tiny.bin"
sha=be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21
check(){ printf '%s  %s\n' "$sha" "$1" | shasum -a 256 -c -; }
if test -s "$model" && check "$model"; then exit 0; fi
curl -fSL --retry 3 -C - -o "$model.part" https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny.bin
check "$model.part"
mv "$model.part" "$model"
