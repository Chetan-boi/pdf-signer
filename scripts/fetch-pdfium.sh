#!/usr/bin/env bash
# Download prebuilt PDFium shared libraries from bblanchon/pdfium-binaries into ./libs/.
#
# Usage: scripts/fetch-pdfium.sh [platform ...]
#   platforms: macos-arm64 macos-x64 windows-x64 windows-arm64 linux-x64 (default: host platform)
#
# The version is pinned to the PDFium API that pdfium-render's `pdfium_latest`
# feature binds against.
set -euo pipefail

PDFIUM_VERSION="${PDFIUM_VERSION:-8125}"
BASE_URL="https://github.com/bblanchon/pdfium-binaries/releases/download/chromium/${PDFIUM_VERSION}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"

host_platform() {
  local os arch
  case "$(uname -s)" in
    Darwin) os=macos ;;
    Linux) os=linux ;;
    MINGW*|MSYS*|CYGWIN*) os=windows ;;
    *) echo "unsupported OS: $(uname -s)" >&2; exit 1 ;;
  esac
  case "$(uname -m)" in
    arm64|aarch64) arch=arm64 ;;
    x86_64|amd64) arch=x64 ;;
    *) echo "unsupported architecture: $(uname -m)" >&2; exit 1 ;;
  esac
  echo "${os}-${arch}"
}

fetch() {
  local platform="$1" asset lib src
  case "$platform" in
    macos-arm64)   asset=pdfium-mac-arm64.tgz;   lib=libpdfium.dylib; src=lib ;;
    macos-x64)     asset=pdfium-mac-x64.tgz;     lib=libpdfium.dylib; src=lib ;;
    windows-x64)   asset=pdfium-win-x64.tgz;     lib=pdfium.dll;      src=bin ;;
    windows-arm64) asset=pdfium-win-arm64.tgz;   lib=pdfium.dll;      src=bin ;;
    linux-x64)     asset=pdfium-linux-x64.tgz;   lib=libpdfium.so;    src=lib ;;
    linux-arm64)   asset=pdfium-linux-arm64.tgz; lib=libpdfium.so;    src=lib ;;
    *) echo "unknown platform '$platform'" >&2; exit 1 ;;
  esac
  local dest="$ROOT/libs/$platform"
  if [[ -f "$dest/$lib" && -d "$dest/licenses" ]]; then
    echo "libs/$platform/$lib already present"
    return
  fi
  local tmp
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' RETURN
  echo "Downloading $asset (chromium/$PDFIUM_VERSION)..."
  curl -fsSL --retry 3 -o "$tmp/$asset" "$BASE_URL/$asset"
  mkdir -p "$tmp/x"
  tar -xzf "$tmp/$asset" -C "$tmp/x"
  mkdir -p "$dest"
  cp "$tmp/x/$src/$lib" "$dest/$lib"
  # PDFium and its bundled third-party components, plus the pdfium-binaries build scripts' license.
  rm -rf "$dest/licenses"
  cp -R "$tmp/x/licenses" "$dest/licenses"
  [[ -f "$tmp/x/LICENSE" ]] && cp "$tmp/x/LICENSE" "$dest/licenses/pdfium-binaries.txt"
  rm -f "$dest/PDFIUM_LICENSE"
  echo "Installed libs/$platform/$lib"
}

if [[ $# -eq 0 ]]; then
  set -- "$(host_platform)"
fi
for p in "$@"; do
  fetch "$p"
done
