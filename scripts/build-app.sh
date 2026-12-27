#!/bin/bash
# VEdit.app を作り、配布用の zip (dist/VEdit-<版>.zip) にする。
# 使い方: scripts/build-app.sh [--universal]
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION=$(cat VERSION)
APP=dist/VEdit.app
TARGETS=(aarch64-apple-darwin)
if [[ "${1:-}" == "--universal" ]]; then
  TARGETS=(aarch64-apple-darwin x86_64-apple-darwin)
fi

# Homebrew の cargo は x86_64 向けの標準ライブラリを持たないので、あれば rustup の cargo を使う
CARGO=cargo
if [[ -x "$HOME/.cargo/bin/rustup" ]]; then
  CARGO="$HOME/.cargo/bin/cargo"
  export RUSTC="$HOME/.cargo/bin/rustc"
fi

BINS=()
for t in "${TARGETS[@]}"; do
  [[ "$CARGO" != cargo ]] && "$HOME/.cargo/bin/rustup" target add "$t" >/dev/null 2>&1
  MACOSX_DEPLOYMENT_TARGET=14.0 "$CARGO" build --release -p vedit --target "$t"
  BINS+=("target/$t/release/vedit")
done
mkdir -p dist
BIN=dist/vedit-bin
lipo -create "${BINS[@]}" -output "$BIN"
/usr/bin/strip "$BIN"

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
mv "$BIN" "$APP/Contents/MacOS/VEdit"
cp packaging/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>VEdit</string>
  <key>CFBundleDisplayName</key><string>VEdit</string>
  <key>CFBundleIdentifier</key><string>com.kustomape.vedit</string>
  <key>CFBundleExecutable</key><string>VEdit</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>CFBundleDevelopmentRegion</key><string>ja</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticTermination</key><false/>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>Markdown</string>
      <key>CFBundleTypeRole</key><string>Editor</string>
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>LSItemContentTypes</key>
      <array><string>net.daringfireball.markdown</string><string>public.plain-text</string></array>
    </dict>
  </array>
</dict>
</plist>
PLIST

# Developer ID が無いので ad-hoc 署名 (Apple Silicon で動かすのに必要)
codesign --force --deep --sign - "$APP"

ZIP="dist/VEdit-${VERSION}.zip"
rm -f "$ZIP"
ditto -c -k --keepParent "$APP" "$ZIP"
echo "作成: $APP"
echo "作成: $ZIP"
shasum -a 256 "$ZIP"
