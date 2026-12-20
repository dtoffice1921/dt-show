#!/usr/bin/env bash
# Builds "DT Show.app" (universal: Apple Silicon + Intel) and a DMG on macOS.
#
# Usage (from anywhere):  macos/build-app.sh
#
# Environment:
#   DT_SHOW_ARCHS           "aarch64 x86_64" (default) or just "aarch64" for a faster local build
#   DT_SHOW_BUNDLE_ID       bundle identifier (default com.dtoffice.dtshow)
#   DT_SHOW_SIGN_IDENTITY   codesign identity, e.g. "Developer ID Application: …" (default "-" = ad-hoc)
#   DT_SHOW_NOTARY_PROFILE  notarytool keychain profile; when set (with a real identity) the DMG
#                           is notarized and stapled
#   DT_SHOW_BUILD           CFBundleVersion (default: git commit count)
set -euo pipefail

cd "$(dirname "$0")/.."
ROOT=$(pwd)

ARCHS=${DT_SHOW_ARCHS:-"aarch64 x86_64"}
BUNDLE_ID=${DT_SHOW_BUNDLE_ID:-com.dtoffice.dtshow}
IDENTITY=${DT_SHOW_SIGN_IDENTITY:--}
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
BUILD=${DT_SHOW_BUILD:-$(git rev-list --count HEAD 2>/dev/null || echo 1)}
export MACOSX_DEPLOYMENT_TARGET=11.0

OUT="$ROOT/target/macos"
APP="$OUT/DT Show.app"
DMG="$OUT/DT-Show-$VERSION.dmg"
rm -rf "$APP" "$DMG" "$OUT/dmg"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

binaries=()
for arch in $ARCHS; do
  target="$arch-apple-darwin"
  if command -v rustup >/dev/null; then rustup target add "$target" >/dev/null; fi
  echo "==> cargo build --release --target $target"
  cargo build --release --locked --target "$target"
  binaries+=("$ROOT/target/$target/release/dt-show")
done

if [ "${#binaries[@]}" -gt 1 ]; then
  lipo -create -output "$APP/Contents/MacOS/dt-show" "${binaries[@]}"
else
  cp "${binaries[0]}" "$APP/Contents/MacOS/dt-show"
fi

sed -e "s/__VERSION__/$VERSION/g" -e "s/__BUILD__/$BUILD/g" -e "s/__BUNDLE_ID__/$BUNDLE_ID/g" \
  macos/Info.plist >"$APP/Contents/Info.plist"
plutil -lint "$APP/Contents/Info.plist"
cp macos/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"
# License notices travel with the binary (DT Show menu > Giấy phép mã nguồn mở…).
cp LICENSE "$APP/Contents/Resources/LICENSE.txt"
cp THIRD-PARTY-LICENSES.html "$APP/Contents/Resources/"
cp assets/fonts/OFL.txt "$APP/Contents/Resources/Inter-OFL.txt"
printf 'APPL????' >"$APP/Contents/PkgInfo"

echo "==> codesign ($IDENTITY)"
if [ "$IDENTITY" = "-" ]; then
  codesign --force --sign - "$APP"
else
  codesign --force --options runtime --timestamp --sign "$IDENTITY" "$APP"
fi
codesign --verify --strict --verbose=2 "$APP"

echo "==> DMG"
mkdir -p "$OUT/dmg"
cp -R "$APP" "$OUT/dmg/"
ln -s /Applications "$OUT/dmg/Applications"
# ULMO = LZMA, the smallest DMG format (macOS 10.15+; the app needs 11 anyway).
hdiutil create -volname "DT Show" -srcfolder "$OUT/dmg" -ov -format ULMO "$DMG" >/dev/null
rm -rf "$OUT/dmg"
if [ "$IDENTITY" != "-" ]; then
  codesign --force --timestamp --sign "$IDENTITY" "$DMG"
fi

if [ -n "${DT_SHOW_NOTARY_PROFILE:-}" ] && [ "$IDENTITY" != "-" ]; then
  echo "==> notarize"
  xcrun notarytool submit "$DMG" --keychain-profile "$DT_SHOW_NOTARY_PROFILE" --wait
  xcrun stapler staple "$DMG"
fi

lipo -info "$APP/Contents/MacOS/dt-show"
echo "Done: $APP"
echo "      $DMG"
