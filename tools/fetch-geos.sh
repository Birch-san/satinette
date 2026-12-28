#!/bin/sh
# Fetch the GEOS sources that the workspace builds statically.
# Pinned to the release bundled with Ink/Stitch v3.3.0 (via shapely), so that
# buffers, offsets and overlay results match the reference implementation.
set -eu
VERSION=3.13.1
SHA256=df2c50503295f325e7c8d7b783aca8ba4773919cde984193850cf9e361dfd28c
cd "$(dirname "$0")/../vendor/geos-src"
if [ -f source/Version.txt ] && grep -q "GEOS_VERSION_MINOR=13" source/Version.txt; then
    echo "GEOS $VERSION already present"
    exit 0
fi
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
curl -fsSL -o "$TMP/geos.tar.bz2" "https://download.osgeo.org/geos/geos-$VERSION.tar.bz2"
ACTUAL=$( (shasum -a 256 "$TMP/geos.tar.bz2" 2>/dev/null || sha256sum "$TMP/geos.tar.bz2") | cut -d' ' -f1)
if [ "$ACTUAL" != "$SHA256" ]; then
    echo "checksum mismatch for geos-$VERSION.tar.bz2: got $ACTUAL" >&2
    exit 1
fi
rm -rf source
mkdir source
tar -xjf "$TMP/geos.tar.bz2" -C source --strip-components=1
rm -rf source/tests source/doc
echo "GEOS $VERSION fetched into vendor/geos-src/source"
