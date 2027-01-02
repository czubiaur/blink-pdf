#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
if [ "$(uname -sm)" != "Darwin arm64" ]; then
    echo "This PDFium build requires macOS ARM64." >&2
    exit 1
fi
archive=$(mktemp)
trap 'rm -f "$archive"' EXIT
curl -fLsS https://github.com/bblanchon/pdfium-binaries/releases/download/chromium/8179/pdfium-mac-arm64.tgz -o "$archive"
echo "44b7c6f55dd33454d0909728bd0adf6c86a8e141b36f07a6b6f50e228e1dfb46  $archive" | shasum -a 256 -c -
mkdir -p native/pdfium
tar -xzf "$archive" -C native/pdfium
file native/pdfium/lib/libpdfium.dylib
