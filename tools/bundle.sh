#!/bin/zsh
# Build "Hydra.app" so the dev build launches through LaunchServices
# like a shipped Mac app. Usage: tools/bundle.sh
#
# Self-contained but not notarized: FFmpeg, dav1d, libtorrent and their
# dependencies are copied from Homebrew into Contents/Frameworks (dylibbundler).
# Ad-hoc signed only. Needs: brew install ffmpeg pkg-config cmake
# libtorrent-rasterbar dylibbundler
set -e
cd "$(dirname "$0")/.."
# The API URLs are compiled in: without a .env the catalogue has no API.
# Defaults: the public endpoints web/.env.example uses.
if [[ ! -f .env ]]; then
  sed -e 's#^MAIN_VITE_API_URL=$#MAIN_VITE_API_URL=https://hydra-api-us-east-1.losbroxas.org#' \
      -e 's#^MAIN_VITE_AUTH_URL=$#MAIN_VITE_AUTH_URL=https://auth.hydralauncher.gg#' \
      -e 's#^MAIN_VITE_CHECKOUT_URL=$#MAIN_VITE_CHECKOUT_URL=https://checkout.hydralauncher.gg#' \
      .env.example > .env
  echo "created .env with the public API URLs"
fi
BRIDGE=crates/hydra-torrent/bridge/prebuilt/macos/lib/libhydra_torrent_bridge.dylib
[[ -f $BRIDGE ]] || tools/build-torrent-bridge-macos.sh
cargo build --release -p hydra-gpui
APP="${HYDRA_APP_OUT:-target/Hydra.app}"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/hydra "$APP/Contents/MacOS/"
# Release builds look for 7-Zip next to the executable: without it, extraction
# that goes through 7-Zip fails.
cp binaries/7zz "$APP/Contents/MacOS/"
# Only one of its two architectures comes signed, and signing the app needs both.
codesign --force --sign - "$APP/Contents/MacOS/7zz"
if [[ -f packaging/macos/icon.icns ]]; then
  cp packaging/macos/icon.icns "$APP/Contents/Resources/icon.icns"
fi
cp "$BRIDGE" target/release/
dylibbundler -od -b -x "$APP/Contents/MacOS/hydra" -d "$APP/Contents/Frameworks" \
  -p @executable_path/../Frameworks/ -s target/release -s "$(dirname "$BRIDGE")" >/dev/null
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Hydra</string>
  <key>CFBundleIdentifier</key><string>gg.hydralauncher.hydra-dev</string>
  <key>CFBundleExecutable</key><string>hydra</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>CFBundleURLTypes</key>
  <array>
    <dict>
      <key>CFBundleURLName</key><string>Hydra Launcher</string>
      <key>CFBundleURLSchemes</key><array><string>hydralauncher</string></array>
    </dict>
  </array>
</dict>
</plist>
PLIST
codesign --force --sign - "$APP" >/dev/null 2>&1 || true
# hydralauncher:// links (the theme store's Install, install-source, profile)
# open this app from now on
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$APP" || true
echo "$APP"
