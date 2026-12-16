#!/bin/bash
# Bootstrap a source checkout. Keep the existing app, phone pairing and credentials intact.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$PATH:$HOME/.cargo/bin:$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin"
native_path=/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin
dest="$HOME/Applications/Sidehand.app"
deps=0 extras=0 check=0 build_only=0
die() { printf 'TapAcross: %s\n' "$*" >&2; exit 1; }
for opt in "$@"; do
    case "$opt" in
        --install-deps) deps=1 ;;
        --extras) extras=1 ;;
        --check) check=1 ;;
        --build-only) build_only=1 ;;
        -h|--help)
            echo 'Usage: ./scripts/setup.sh [--install-deps] [--extras] [--check | --build-only]'
            echo 'Default: set up local speech, build, install a new Mac app and open it.'
            echo '--install-deps  Install missing packages with an existing Homebrew.'
            echo '--extras        Include local routing, captions and isolated Chrome support.'
            echo '--check         Check prerequisites only. Never install, build or launch.'
            echo '--build-only    Prepare speech and build the bundle without login or launch.'
            exit 0 ;;
        *) die "Unknown option $opt. Try --help." ;;
    esac
done
[[ $(uname -s) == Darwin ]] || die "Run this on a Mac."
xcrun --find swiftc >/dev/null 2>&1 || die "Run xcode-select --install and finish the Apple installer."
export CARGO_TARGET_DIR="$PWD/target"
if (( ! build_only && ! check )); then
    if [[ -e "$dest" || -L "$dest" ]]; then
        die "Existing $dest preserved. Run python3 scripts/doctor.py or follow README > Updating."
    fi
    python3 scripts/doctor.py --ports-free
fi
need=()
command -v cargo >/dev/null && command -v rustc >/dev/null || need+=(rust)
command -v uv >/dev/null || need+=(uv)
has_native() { PATH="$native_path" command -v "$1" >/dev/null; }
if (( ! build_only )); then
    [[ -x "$HOME/.local/bin/codex" ]] || has_native codex || need+=(codex)
fi
if (( extras )); then
    has_native node && command -v npm >/dev/null || need+=(node)
    has_native llama-server || need+=(llama.cpp)
    [[ -x "$HOME/.local/bin/yt-dlp" ]] || has_native yt-dlp || need+=(yt-dlp)
    [[ -d '/Applications/Google Chrome.app' || -d "$HOME/Applications/Google Chrome.app" ]] || need+=(google-chrome)
fi
if (( ${#need[@]} )); then
    [[ -z "${TAPACROSS_RECHECK:-}" ]] || die "Tools still missing from the app path: ${need[*]}"
    printf 'Missing: %s\n' "${need[*]}"
    (( deps && ! check )) || die "Review the list, then rerun with --install-deps or install the missing tools yourself."
    command -v brew >/dev/null || die "Install Homebrew from https://brew.sh or supply the dependencies manually."
    for package in "${need[@]}"; do
        case "$package" in
            codex|google-chrome) brew install --cask "$package" ;;
            *) brew install "$package" ;;
        esac
    done
    # Resolve again, including which executables a Finder-launched app can see.
    export TAPACROSS_RECHECK=1
    exec ./scripts/setup.sh "$@"
fi
rustc --version | awk '{split($2,v,"."); exit !(v[1]>1 || (v[1]==1 && v[2]>=90))}' || die "Rust 1.90+ required."
if (( ! build_only )); then
    codex_bin=codex
    if [[ -x "$HOME/.local/bin/codex" ]]; then codex_bin="$HOME/.local/bin/codex"; fi
    PATH="$native_path" "$codex_bin" --version
    if ! PATH="$native_path" "$codex_bin" login status >/dev/null 2>&1; then
        (( deps && ! check )) || die "Run codex login with ChatGPT, then rerun setup."
        PATH="$native_path" "$codex_bin" login
        PATH="$native_path" "$codex_bin" login status >/dev/null 2>&1 || die "Finish Codex sign-in before continuing."
    fi
fi
echo "Build prerequisites found."
if (( check )); then exit 0; fi
./scripts/install-speech.sh
if (( extras )); then
    ./scripts/install-browser.sh
    ./scripts/install-live.sh
fi
cargo build --release --locked
./scripts/native.sh
app=target/release/Sidehand.app
codesign --verify --deep --strict "$app"
echo "Built and checked $app"
if (( build_only )); then exit 0; fi
mkdir -p "$HOME/Applications"
stage=$(mktemp -d "$HOME/Applications/.tapacross.XXXXXX")
trap 'rm -rf "$stage"' EXIT
ditto "$app" "$stage/Sidehand.app"
codesign --verify --deep --strict "$stage/Sidehand.app"
[[ ! -e "$dest" && ! -L "$dest" ]] || die "Destination changed. Existing app preserved."
mv -n "$stage/Sidehand.app" "$dest"
[[ ! -e "$stage/Sidehand.app" ]] || die "Installation interrupted. Inspect $dest."
open "$dest"
python3 scripts/doctor.py --wait
echo 'Press Control-Option-Space. Start with a typed request. See README > First run.'
