#!/bin/sh
set -eu
mkdir -p "$HOME/.cache/sidehand"
npm install --prefix "$HOME/.cache/sidehand" --ignore-scripts --no-audit --no-fund playwright-core@1.66.0-alpha-2026-12-10
