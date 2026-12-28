# Running Ink/Stitch's own Python modules

Some Ink/Stitch results cannot be reproduced by running the binary (`tools/oracle.sh`): auto-satin picks
start nodes and jumps out of Python sets of strings, whose order changes from run to run. These scripts run the
modules of the installed Ink/Stitch v3.3.0 directly, with a patch where needed.

- `extract.py`: unpacks the pure-Python modules of the installed PyInstaller bundle into `./pyz/` (reads the local
  binary only). `mkmerged.sh` then builds `merged/` (those modules plus links to the bundle's native libraries);
  link the bundle's `Resources/fonts` and `Resources/symbols` into `merged/` too.
- `run.sh script.py args…` runs a script against `merged/` with Python 3.12 (`PYORACLE_DIR`, `PYTHON`).
- `auto_satin_lettering.py out.zip base.svg [batch lettering args…]`: batch lettering with auto-satin's node
  sets made ordered (ties broken in graph order, as ours do). Source of `*.python.csv` lettering fixtures.
- `auto_satin_route.py in.svg out.svg PRESERVE_ORDER(0/1) TRIM(0/1)`: auto-route every satin and stroke of a
  document, same patch, dumping the operations to stderr. Sew `out.svg` with `tools/oracle.sh csv`.

Give each run an empty `HOME`, stdin from `/dev/null` and a timeout, as `tools/oracle.sh` does.
