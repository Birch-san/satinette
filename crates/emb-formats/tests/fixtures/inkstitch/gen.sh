#!/bin/zsh
# usage: gen.sh out_dir svg...   (each oracle run: stdin from /dev/null, killed after 60 s)
IS="$HOME/Library/Application Support/org.inkscape.Inkscape/config/inkscape/extensions/inkstitch/inkstitch.app/Contents/MacOS/inkstitch"
out=$1; shift
for f in "$@"; do
  b=$(basename "$f" .svg)
  for fmt in csv jef; do
    perl -e 'alarm 60; exec @ARGV' "$IS" --extension=output --format=$fmt "$f" < /dev/null > "$out/$b.$fmt" 2> "$out/$b.$fmt.err"
    echo "$b $fmt rc=$?"
  done
done
