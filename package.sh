#!/usr/bin/env bash
# Build a standalone macOS application bundle with PDFium embedded.
#
#   ./package.sh               build for the host architecture
#   ./package.sh --universal   build a universal (arm64 + x86_64) bundle
#
# Output (in dist/):
#   PDF Signer.app                                 the application
#   PDF-Signer-<version>-macos-<arch>.zip          zipped bundle for distribution
#   pdf-signer-cli-<version>-macos-<arch>.tar.gz   command-line tool
#
# The bundle layout is:
#   PDF Signer.app/Contents/MacOS/pdf-signer-gui      GUI executable
#   PDF Signer.app/Contents/MacOS/pdf-signer          CLI executable
#   PDF Signer.app/Contents/Frameworks/libpdfium.dylib
#   PDF Signer.app/Contents/Resources/AppIcon.icns
#   PDF Signer.app/Contents/Resources/branding/       logos from ./branding, if any
# The GUI looks for PDFium in ../Frameworks relative to its executable, so the
# bundle runs anywhere without further setup.
set -euo pipefail

cd "$(dirname "$0")"
ROOT="$(pwd)"
APP_NAME="PDF Signer"
BUNDLE_ID="io.github.chetan-boi.pdf-signer"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "package.sh builds a macOS bundle and must run on macOS (use package.ps1 on Windows)." >&2
  exit 1
fi

UNIVERSAL=0
case "${1:-}" in
  --universal) UNIVERSAL=1 ;;
  "") ;;
  *) echo "usage: $0 [--universal]" >&2; exit 2 ;;
esac

host_arch="$(uname -m)"   # arm64 or x86_64
if [[ $UNIVERSAL -eq 1 ]]; then
  TARGETS=(aarch64-apple-darwin x86_64-apple-darwin)
  LIB_PLATFORMS=(macos-arm64 macos-x64)
  ARCH_LABEL="universal"
elif [[ "$host_arch" == "arm64" ]]; then
  TARGETS=(aarch64-apple-darwin)
  LIB_PLATFORMS=(macos-arm64)
  ARCH_LABEL="arm64"
else
  TARGETS=(x86_64-apple-darwin)
  LIB_PLATFORMS=(macos-x64)
  ARCH_LABEL="x64"
fi

echo "==> Fetching PDFium (${LIB_PLATFORMS[*]})"
scripts/fetch-pdfium.sh "${LIB_PLATFORMS[@]}"

echo "==> Building release binaries (${TARGETS[*]})"
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-11.0}"
for t in "${TARGETS[@]}"; do
  rustup target add "$t" >/dev/null 2>&1 || true
  cargo build --release --locked --target "$t" -p signer-gui -p signer-cli
done

DIST="$ROOT/dist"
APP="$DIST/$APP_NAME.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Frameworks" "$APP/Contents/Resources"

# Merge (or copy) a file built for each target into one output.
merge() {
  local out="$1"; shift
  if [[ $# -gt 1 ]]; then
    lipo -create "$@" -output "$out"
  else
    cp "$1" "$out"
  fi
}

gui_bins=(); cli_bins=(); dylibs=()
for i in "${!TARGETS[@]}"; do
  gui_bins+=("target/${TARGETS[$i]}/release/pdf-signer-gui")
  cli_bins+=("target/${TARGETS[$i]}/release/pdf-signer")
  dylibs+=("libs/${LIB_PLATFORMS[$i]}/libpdfium.dylib")
done
merge "$APP/Contents/MacOS/pdf-signer-gui" "${gui_bins[@]}"
merge "$APP/Contents/MacOS/pdf-signer" "${cli_bins[@]}"
merge "$APP/Contents/Frameworks/libpdfium.dylib" "${dylibs[@]}"
cp assets/icon.icns "$APP/Contents/Resources/AppIcon.icns"
cp LICENSE "$APP/Contents/Resources/LICENSE.txt"
mkdir -p "$APP/Contents/Resources/ThirdPartyLicenses"
cp -R "libs/${LIB_PLATFORMS[0]}/licenses" "$APP/Contents/Resources/ThirdPartyLicenses/pdfium"

# Organisation logos from branding/ (gitignored) make an internal build with
# the logos preinstalled; public builds have none.
logos=()
while IFS= read -r -d '' f; do logos+=("$f"); done < <(find branding -maxdepth 1 -type f \( -iname '*.png' -o -iname '*.jpg' -o -iname '*.jpeg' -o -iname '*.tif' -o -iname '*.tiff' \) -print0 2>/dev/null)
if [[ ${#logos[@]} -gt 0 ]]; then
  mkdir -p "$APP/Contents/Resources/branding"
  cp "${logos[@]}" "$APP/Contents/Resources/branding/"
  echo "==> Bundled ${#logos[@]} logo(s) from branding/"
fi

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$APP_NAME</string>
  <key>CFBundleDisplayName</key><string>$APP_NAME</string>
  <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
  <key>CFBundleExecutable</key><string>pdf-signer-gui</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSHumanReadableCopyright</key><string>Released under the MIT License</string>
</dict>
</plist>
PLIST

echo "==> Ad-hoc code signing"
codesign --force --sign - "$APP/Contents/Frameworks/libpdfium.dylib"
codesign --force --sign - "$APP/Contents/MacOS/pdf-signer"
codesign --force --sign - "$APP"
codesign --verify --deep --strict "$APP"

echo "==> Archiving"
ZIP="$DIST/PDF-Signer-$VERSION-macos-$ARCH_LABEL.zip"
CLI_TGZ="$DIST/pdf-signer-cli-$VERSION-macos-$ARCH_LABEL.tar.gz"
rm -f "$ZIP" "$CLI_TGZ"
ditto -c -k --sequesterRsrc --keepParent "$APP" "$ZIP"
tar -czf "$CLI_TGZ" -C "$APP/Contents/MacOS" pdf-signer

echo
echo "Built $APP"
lipo -info "$APP/Contents/MacOS/pdf-signer-gui"
lipo -info "$APP/Contents/Frameworks/libpdfium.dylib"
echo "Archives:"
ls -lh "$ZIP" "$CLI_TGZ"
