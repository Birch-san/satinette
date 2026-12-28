# Working on this repository

- Read `docs/ARCHITECTURE.md` (decisions and layout) and `docs/STATUS.md` (what is done) first.
- Porting an algorithm from Ink/Stitch? Follow `docs/PORTING.md`: port from v3.3.0, verify against the
  oracle (the user's installed Ink/Stitch), and never claim parity you have not measured.
- Test SVGs for the oracle MUST carry `<inkstitch:inkstitch_svg_version>4</…>` metadata and the oracle must be
  run with `< /dev/null` and a timeout, or it pops a blocking dialog on the user's screen.
- Run the oracle through `tools/oracle.sh` only: its disk cache otherwise serves stale stitch plans.
- Scratch work goes in `../inkstitch-scratch`, beside this repository. Never commit anyone's artwork: fixtures are synthetic.
- Check UI changes with `cargo run -p satinette -- --screenshot /path/out.png [file.svg]`.
- First build needs the GEOS sources: `tools/fetch-geos.sh`.
- Keep `docs/STATUS.md` current when a piece lands.
