#!/bin/sh
# merged/ = extracted .pyc tree + symlinks to the bundle's native extension modules / dylibs
FW="$HOME/Library/Application Support/org.inkscape.Inkscape/config/inkscape/extensions/inkstitch/inkstitch.app/Contents/Frameworks"
rm -rf merged; cp -R pyz merged
cd "$FW"
find . \( -name "*.so" -o -name "*.dylib" \) | while read f; do
  mkdir -p "$OLDPWD/merged/$(dirname "$f")"
  ln -sf "$FW/$f" "$OLDPWD/merged/$f"
done
