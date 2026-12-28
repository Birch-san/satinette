# Building it yourself

A copy you build on your own computer opens without security warnings. You need about 3 GB of disk, and some patience the first time.

## Mac

1. In Terminal, install Apple's developer tools: `xcode-select --install`
2. Install [Rust](https://rustup.rs) (1.95 or later) and [CMake](https://cmake.org/download/) (3.15 or later; `cmake --version` must work in Terminal).
3. Fetch and build:

   ```sh
   git clone https://github.com/Birch-san/satinette
   cd satinette
   tools/fetch-geos.sh
   tools/make-macos-app.sh
   ```

The app is `dist/Satinette.app`. Move it to Applications.

## Windows

1. Install [Git](https://git-scm.com/download/win), [CMake](https://cmake.org/download/) and [Rust](https://rustup.rs). Rust's installer offers the Visual Studio C++ build tools: accept.
2. In **Git Bash**:

   ```sh
   git clone https://github.com/Birch-san/satinette
   cd satinette
   tools/fetch-geos.sh
   cargo build --release -p satinette
   ```

The app is `target/release/satinette.exe`. On an Arm PC the downloaded x64 app should run too, through Windows' emulation; neither
has been tried.

## Linux

The steps are the same as for Windows, in a terminal, with your distribution's C++ compiler. Untested. Affinity has no official Linux version, so
this is for opening SVG files.

## For developers

Read [CLAUDE.md](../CLAUDE.md), [ARCHITECTURE.md](ARCHITECTURE.md) and [PORTING.md](PORTING.md).

```sh
cargo run --release -p satinette          # the app
cargo test --workspace                             # the tests
cargo run -p stitchctl -- convert in.svg -o out.pes
cargo run -p stitchctl -- stats in.svg
docs/examples/make.py                              # redraw the example designs
cargo run -p satinette -- --screenshot out.png --size 1440x860 --realistic docs/examples/whale.svg
```

### Making a release

1. Set the version in `Cargo.toml`, build once so that `Cargo.lock` follows, update `docs/release-notes.md`, and commit.
2. `git tag v0.1.0 && git push origin v0.1.0`. GitHub builds and tests the Mac (Apple silicon and Intel) and Windows apps, and prepares
   a draft release.
3. Download both, try them, then publish the draft.

The Mac app has an *ad-hoc* signature, which is free and needs no Apple account. It proves nothing about who made the app, so macOS still
warns; but without it, a downloaded copy is called damaged and can't be opened at all. A warning-free app needs Apple's paid Developer
Program (a Developer ID and notarization). On Windows, a code-signing certificate does the same job.
