#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
app=target/release/Sidehand.app
mkdir -p "$app/Contents/MacOS"
cp native/Info.plist "$app/Contents/"
swiftc -swift-version 5 -O native/*.swift -o "$app/Contents/MacOS/Sidehand"
cp target/release/velotap "$app/Contents/MacOS/sidehand-engine"
mkdir -p "$app/Contents/Resources"
cp scripts/speech.sh scripts/sensevoice.py "$app/Contents/Resources/"
codesign --force --sign - "$app/Contents/MacOS/sidehand-engine"
codesign --force --sign - "$app"
