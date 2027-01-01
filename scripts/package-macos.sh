#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

VERSION="${1:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)}"
ARCH="$(uname -m)"
APP_NAME="Logi Z407 Digipuck"
APP="${ROOT}/dist/${APP_NAME}.app"
ZIP="${ROOT}/dist/Logi-Z407-Digipuck-v${VERSION}-macos-${ARCH}.zip"

echo "Building release binary for ${ARCH}..."
cargo build --release --bin logi-z407-digipuck

rm -rf "${APP}" "${ZIP}"
mkdir -p "${APP}/Contents/MacOS" "${APP}/Contents/Resources"

cp "${ROOT}/target/release/logi-z407-digipuck" "${APP}/Contents/MacOS/logi-z407-digipuck"
cp "${ROOT}/assets/AppIcon.icns" "${APP}/Contents/Resources/AppIcon.icns"

cat > "${APP}/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleDisplayName</key>
    <string>${APP_NAME}</string>
    <key>CFBundleExecutable</key>
    <string>logi-z407-digipuck</string>
    <key>CFBundleIconFile</key>
    <string>AppIcon</string>
    <key>CFBundleIdentifier</key>
    <string>com.samyooole.logi-z407-digipuck</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>${APP_NAME}</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>${VERSION}</string>
    <key>CFBundleVersion</key>
    <string>${VERSION}</string>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.utilities</string>
    <key>LSMinimumSystemVersion</key>
    <string>13.0</string>
    <key>NSBluetoothAlwaysUsageDescription</key>
    <string>Logi Z407 Digipuck uses Bluetooth to control your Z407 speaker.</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSPrincipalClass</key>
    <string>NSApplication</string>
</dict>
</plist>
PLIST

xattr -cr "${APP}" 2>/dev/null || true
codesign --force --deep --timestamp=none --sign - "${APP}"
codesign --verify --deep --strict --verbose=2 "${APP}"

ditto -c -k --keepParent "${APP}" "${ZIP}"
echo "Created ${ZIP}"
