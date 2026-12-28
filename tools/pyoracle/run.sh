#!/bin/sh
# run a python script against the installed Ink/Stitch v3.3.0's own modules: run.sh script.py args...
# PYORACLE_DIR: the folder holding merged/ (default: this folder); PYTHON: a Python 3.12 (Ink/Stitch's version)
dir=${PYORACLE_DIR:-$(cd "$(dirname "$0")" && pwd)}
cd "$dir/merged" && exec "${PYTHON:-python3.12}" -I -c "import sys; sys.path.insert(0, '.'); sys.argv = sys.argv[1:]; exec(compile(open(sys.argv[0]).read(), sys.argv[0], 'exec'))" "$@"
