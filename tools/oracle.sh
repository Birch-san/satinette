#!/bin/sh
# Run the installed Ink/Stitch v3.3.0 (the "oracle") headless on one SVG and write its output to stdout.
#
#   tools/oracle.sh csv some.svg > ref.csv
#   tools/oracle.sh jef some.svg > ref.jef
#   tools/oracle.sh lettering base.svg --text=Abc --font="Chopin Script" --file-formats=svg,csv > out.zip
#     (Ink/Stitch's batch lettering: base.svg is the document the text is added to; the zip holds
#     one file per format. Batch lettering always sews every other line backwards.)
#   tools/oracle.sh extension auto_satin file.svg --id=a --id=b --trim=true > out.svg
#     (any other extension: its arguments, then the SVG; the changed document comes out on stdout)
#
# Why this wrapper:
# - Ink/Stitch keeps a disk cache of stitch groups under ~/Library/Application Support/inkstitch/cache, and it
#   returns stale results: entries left by the user's own Inkscape sessions, and entries from an earlier run on a
#   *different* file, both came back instead of a fresh computation (Dec 2026). Each run
#   therefore gets its own empty HOME, so it starts with an empty cache and never touches the user's.
# - stdin from /dev/null and a timeout, so a dialog (e.g. "Unversioned Ink/Stitch SVG") can never block.
#   The SVG must still carry <inkstitch:inkstitch_svg_version>4</...> metadata.
set -eu
format=${1:?usage: oracle.sh csv|jef file.svg}
svg=${2:?usage: oracle.sh csv|jef file.svg}
IS="$HOME/Library/Application Support/org.inkscape.Inkscape/config/inkscape/extensions/inkstitch/inkstitch.app/Contents/MacOS/inkstitch"
scratch=${ORACLE_SCRATCH:-${TMPDIR:-/tmp}/inkstitch-oracle}
mkdir -p "$scratch"
home=$(mktemp -d "$scratch/run.XXXXXX")
trap 'rm -rf "$home"' EXIT
if [ "$format" = extension ]; then
    name=$2; svg=${3:?usage: oracle.sh extension NAME file.svg [args...]}
    shift 3
    HOME="$home" perl -e 'alarm shift; exec @ARGV' "${ORACLE_TIMEOUT:-180}" \
        "$IS" --extension="$name" "$@" "$svg" < /dev/null
    exit
fi
if [ "$format" = lettering ]; then
    shift 2
    HOME="$home" perl -e 'alarm shift; exec @ARGV' "${ORACLE_TIMEOUT:-180}" \
        "$IS" --extension=batch_lettering "$@" "$svg" < /dev/null
    exit
fi
HOME="$home" perl -e 'alarm shift; exec @ARGV' "${ORACLE_TIMEOUT:-180}" \
    "$IS" --extension=output --format="$format" "$svg" < /dev/null
