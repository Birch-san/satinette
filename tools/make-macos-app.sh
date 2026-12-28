#!/bin/sh
# Build the app and wrap it in a macOS .app bundle under dist/.
#
#   tools/make-macos-app.sh               for this Mac's own processor
#   tools/make-macos-app.sh --universal   for Apple silicon and Intel; needs both Rust targets:
#                                         rustup target add aarch64-apple-darwin x86_64-apple-darwin
#   ... --zip                             also write dist/*.zip, as attached to releases
#
# The bundle gets an ad-hoc signature: free, no Apple account, says nothing about who made it. It still
# matters. Without one, macOS calls a downloaded copy "damaged" and offers no way to open it; with one, it
# says the developer is unknown, and System Settings > Privacy & Security has an Open Anyway button.
set -eu
cd "$(dirname "$0")/.."
UNIVERSAL= ZIP=
for a in "$@"; do
    case $a in
        --universal) UNIVERSAL=1 ;;
        --zip) ZIP=1 ;;
        *) echo "unknown option $a" >&2; exit 2 ;;
    esac
done
export MACOSX_DEPLOYMENT_TARGET=11.0
# Rust writes source paths into programs, for its error messages: leave the name of whoever built this out of them.
# (Its own target folder, so that ordinary builds, made without these flags, are not thrown away each time.)
export RUSTFLAGS="--remap-path-prefix=$PWD=. --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=cargo --remap-path-prefix=$HOME=home"
export CARGO_TARGET_DIR=target/app
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
APP="dist/Satinette.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
BIN="$APP/Contents/MacOS/satinette"
if [ -n "$UNIVERSAL" ]; then
    ARCH=universal
    for t in aarch64-apple-darwin x86_64-apple-darwin; do
        cargo build --release --locked -p satinette --target $t
    done
    lipo -create -output "$BIN" "$CARGO_TARGET_DIR"/*-apple-darwin/release/satinette
else
    ARCH=$(uname -m)
    cargo build --release --locked -p satinette
    cp "$CARGO_TARGET_DIR/release/satinette" "$BIN"
fi
strip -S "$BIN" # debug information only
cp LICENSE CREDITS.md "$APP/Contents/Resources/"
python3 tools/third-party-licenses.py "$APP/Contents/Resources/THIRD-PARTY-LICENSES.txt" aarch64-apple-darwin
[ -f assets/AppIcon.icns ] && cp assets/AppIcon.icns "$APP/Contents/Resources/"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Satinette</string>
    <key>CFBundleDisplayName</key><string>Satinette</string>
    <key>CFBundleIdentifier</key><string>io.github.birch-san.satinette</string>
    <key>CFBundleExecutable</key><string>satinette</string>
    <key>CFBundleIconFile</key><string>AppIcon</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>${VERSION}</string>
    <key>CFBundleVersion</key><string>${VERSION}</string>
    <key>LSMinimumSystemVersion</key><string>11.0</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>CFBundleDocumentTypes</key>
    <array>
        <dict>
            <key>CFBundleTypeName</key><string>SVG document</string>
            <key>CFBundleTypeRole</key><string>Viewer</string>
            <key>LSItemContentTypes</key><array><string>public.svg-image</string></array>
        </dict>
    </array>
</dict>
</plist>
PLIST
codesign --force --sign - "$APP"
codesign --verify --deep --strict "$APP"
echo "built $APP"
if [ -n "$ZIP" ]; then
    OUT="dist/satinette-$VERSION-macos-$ARCH.zip"
    rm -f "$OUT"
    ditto -c -k --keepParent "$APP" "$OUT"
    echo "built $OUT"
fi
