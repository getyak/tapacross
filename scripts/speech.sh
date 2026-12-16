#!/bin/sh
set -eu
model="${HOME}/.cache/velotap/ggml-tiny.bin"
test -s "$model" || { echo "Run scripts/model.sh first" >&2; exit 1; }
exec whisper-server --host 127.0.0.1 --port 18281 -m "$model" -l zh -bo 1 -bs 1 -nf -t 4 --prompt "打开时钟。世界时钟，闹钟，秒表，计时器。下一个，上一个，停止。电脑打开计算器，同时手机打开秒表。"
