#!/bin/bash
set -eu
cd "$(dirname "$0")/.."
: "${DEV_PROFILE:?Set DEV_PROFILE to a development provisioning profile}"
: "${DEV_TEAM:?Set DEV_TEAM to the signing team}"
: "${DEV_SIGN:?Set DEV_SIGN to the development identity}"
dir=target/pocket
app="$dir/TapAcross.app"
mkdir -p "$app"
bundle=com.getyak.tapacross.pocket
cat >"$app/Info.plist" <<EOF
<plist version="1.0"><dict>
<key>CFBundleName</key><string>TapAcross</string>
<key>CFBundleDisplayName</key><string>TapAcross</string>
<key>CFBundleExecutable</key><string>TapAcross</string>
<key>CFBundleIdentifier</key><string>$bundle</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>2</string>
<key>CFBundleShortVersionString</key><string>0.6.0</string>
<key>MinimumOSVersion</key><string>17.0</string>
<key>UIDeviceFamily</key><array><integer>1</integer></array>
<key>UILaunchScreen</key><dict/>
<key>UISupportedInterfaceOrientations</key><array><string>UIInterfaceOrientationPortrait</string></array>
</dict></plist>
EOF
cat >"$dir/entitlements.plist" <<EOF
<plist version="1.0"><dict>
<key>application-identifier</key><string>$DEV_TEAM.$bundle</string>
<key>com.apple.developer.team-identifier</key><string>$DEV_TEAM</string>
<key>get-task-allow</key><true/>
</dict></plist>
EOF
cp "$DEV_PROFILE" "$app/embedded.mobileprovision"
xcrun --sdk iphoneos swiftc -swift-version 5 -target arm64-apple-ios17.0 -sdk "$(xcrun --sdk iphoneos --show-sdk-path)" -parse-as-library native/Canvas.swift companion/Pocket.swift -o "$app/TapAcross"
codesign --force --sign "$DEV_SIGN" --entitlements "$dir/entitlements.plist" "$app"
codesign -v --strict "$app"
