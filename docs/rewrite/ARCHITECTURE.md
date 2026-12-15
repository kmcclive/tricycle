# Tricycle Rust + GPUI rewrite

This directory documents the Rust rewrite of Tricycle. The legacy C# app stays
in the repository root until the rewrite reaches feature parity; both are built
from the same checkout.

## Goals

1. Replace the Xamarin.Forms/WPF UI with a GPU-accelerated
   [GPUI](https://gpui.rs) desktop UI that runs on Windows, macOS and Linux.
2. Move all transcode planning into a testable, UI-independent Rust core.
3. Close the long-standing upstream issues that the legacy architecture made
   hard: queueing, CLI, folder/pattern sources, bitrate limits, trimming,
   tagging, HDR generalisation, hardware acceleration and translations.

## Workspace layout

```
rust/
  Cargo.toml                 # workspace
  crates/
    tricycle-core/           # domain, probing, ffmpeg command building, queue, settings
    tricycle-cli/            # `tricycle` command-line interface
    tricycle-gpui/           # GPUI desktop front-end
```

`tricycle-core` never spawns a UI and never depends on GPUI, so it is fully
unit-testable on every platform. The CLI and the GPUI app are thin shells over
it.

## Core modules

| Module | Responsibility |
| --- | --- |
| `media` | Media/stream metadata, HDR and colour information, crop parameters, warnings |
| `probe` | ffprobe JSON parsing and inspection |
| `config` | Video/audio/subtitle settings, trim range, codecs, containers |
| `job` | A fully-described transcode job and its ffmpeg arguments |
| `runner` | Executes a job with ffmpeg, parses progress, supports cancellation |
| `crop` | Two-pass automatic black-bar detection via ffmpeg `cropdetect` |
| `source` | Expanding a file, folder, glob pattern or DVD/Blu-ray structure into inputs |
| `queue` | Ordered job queue with explicit state transitions |
| `settings` | Persisted preferences, templates, portable mode |
| `presets` | Built-in and content-based job templates |
| `hardware` | Encoder capability detection (NVENC, QuickSync, VideoToolbox) |
| `i18n` | English/French UI strings |

## Building

```powershell
cd rust
cargo test          # core + CLI unit/integration tests
cargo build         # builds every crate, including the GPUI app
cargo run -p tricycle-gpui
```

The legacy Windows app is built with `tools/build-windows.ps1` from the repo
root; see that script for the required SDK/Build Tools combination.

## Portability

- Settings live in the per-user config directory by default.
- Dropping a `tricycle.portable` marker file next to the executable stores
  settings beside it instead (upstream issue #145).
- The Rust code has no platform-specific UI dependency; the GPUI backend picks
  the native platform at compile time.
