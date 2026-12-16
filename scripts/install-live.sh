#!/bin/sh
# Optional on-device router. The signed app never installs dependencies itself.
set -eu
command -v llama-server >/dev/null || { echo 'Install llama.cpp with brew install llama.cpp first.' >&2; exit 1; }
dir="$HOME/.cache/sidehand/live"
mkdir -p "$dir"
cd "$dir"
sha=9465e63a22add5354d9bb4b99e90117043c7124007664907259bd16d043bb031
check() { echo "$sha  $1" | shasum -a 256 -c -; }
if [ -f qwen.gguf ] && check qwen.gguf; then exit 0; fi
file=$(mktemp qwen.tmp.XXXXXX)
trap 'rm -f "$file"' EXIT
curl -fL --retry 3 -o "$file" https://huggingface.co/Qwen/Qwen3-0.6B-GGUF/resolve/23749fefcc72300e3a2ad315e1317431b06b590a/Qwen3-0.6B-Q8_0.gguf
check "$file"
mv "$file" qwen.gguf
