# Tricycle (Rust + GPUI)

The Rust rewrite of Tricycle: a video transcoder with a GPU-accelerated GPUI
desktop UI.

```
crates/
  tricycle-core/   # domain model, ffprobe parsing, ffmpeg command building, queue, settings
  tricycle-cli/    # `tricycle` command-line interface
  tricycle-gpui/   # GPUI desktop application
```

## Build and test

```powershell
cargo test                     # core + CLI unit/integration tests
cargo test -p tricycle-gpui    # UI state tests
cargo run -p tricycle-gpui     # launch the desktop app
```

`tricycle-core` does not depend on the UI, so it can be tested on any platform.
The GPUI app builds on Windows, macOS and Linux (see the `gpui` crate for the
Linux system packages).

## CLI

```powershell
cargo run -p tricycle-cli -- --help
cargo run -p tricycle-cli -- probe movie.mkv --json
cargo run -p tricycle-cli -- plan movie.mkv --output out.mp4 --codec h265 --bitrate 4000
cargo run -p tricycle-cli -- queue --file queue.json add movie.mkv --output out.mp4
cargo run -p tricycle-cli -- queue --file queue.json run
```

`plan` never executes anything; `convert` runs ffmpeg. All commands accept a
captured ffprobe document with `--probe-json` for offline use.
