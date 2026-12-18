# Tricycle

Tricycle is an open-source video transcoder. It takes the guesswork out of
converting videos by using layman's terms and providing a reasonable default
configuration. Tricycle is powered by other open-source projects such as
[FFmpeg](https://ffmpeg.org), [x264](https://www.videolan.org/developers/x264.html),
and [x265](http://www.x265.org/).

This branch contains the **Rust + GPUI rewrite** of Tricycle. The previous .NET
implementation has been replaced; its history remains in git.

## Features

* Reads/decodes most video and audio formats
* Writes/encodes to MP4 and MKV
* AVC (H.264) and HEVC (H.265), with software or hardware encoders
  (NVENC, Intel Quick Sync, VideoToolbox - whichever FFmpeg provides)
* AAC, Dolby Digital (AC-3), Dolby TrueHD, DTS and pass-through audio
* 4K and HDR (HDR10/HLG), HDR-to-SDR tone mapping, and wide-gamut handling
* Scales video, detects and crops black bars, crops to an aspect ratio,
  reduces noise
* Subtitles (soft or burned in, all or forced only)
* Multiple audio tracks with mono/stereo/5.1/7.1 mixdown
* File, folder, glob-pattern and DVD/Blu-ray disc sources, with titles and
  chapters
* Job queue, templates, last-used settings, bitrate limits, start/end trimming,
  metadata tagging and portable mode
* English and French UI

## Requirements

* [Rust](https://rustup.rs) 1.85 or newer to build
* FFmpeg and ffprobe at runtime. On Windows a build is bundled under
  `tools/FFmpeg/bin`; on other platforms install FFmpeg with your package
  manager (or set `TRICYCLE_FFMPEG` / `TRICYCLE_FFPROBE`).

The GPUI desktop app builds on Windows, macOS and Linux. On Linux you need the
usual desktop development packages (Wayland/X11, Vulkan, fontconfig).

## Build and run

```powershell
cd rust
cargo test                  # core, CLI and UI state tests
cargo run -p tricycle-gpui  # launch the desktop app
```

## Command line

```powershell
cargo run -p tricycle-cli -- --help
cargo run -p tricycle-cli -- probe movie.mkv --json
cargo run -p tricycle-cli -- plan movie.mkv --output out.mp4 --codec h265 --bitrate 4000
cargo run -p tricycle-cli -- titles D:\VIDEO_TS
cargo run -p tricycle-cli -- queue --file queue.json add movie.mkv --output out.mp4
cargo run -p tricycle-cli -- queue --file queue.json run
```

`plan` never executes anything; `convert` runs FFmpeg. Every command that takes
a source also accepts a captured ffprobe document with `--probe-json` for
offline use.

## Layout

```
rust/
  crates/tricycle-core/   # domain, ffmpeg planning/runner, queue, settings, disc, i18n
  crates/tricycle-cli/    # the `tricycle` command-line interface
  crates/tricycle-gpui/   # the GPUI desktop application
```

See [`docs/rewrite/ARCHITECTURE.md`](docs/rewrite/ARCHITECTURE.md) for the design
and [`docs/rewrite/ISSUE_MAP.md`](docs/rewrite/ISSUE_MAP.md) for the upstream
issue status.

## License

Tricycle is licensed under the [GNU General Public License (GPL) Version 2](COPYING.txt). Please see the [LICENSE file](LICENSE.txt) for more information.

## Help

If you uncover a bug or have a feature request, please create an issue.

## Contributing

Most contributions are welcome, but those not meeting the project's goals or standards may be rejected.

This project makes use of [Git LFS](https://git-lfs.github.com/) for storing images and third-party executables. Please ensure that this is installed before cloning.

To begin, create a branch from `master` for the issue you are working on. Please use the following naming convention.
> \<feature|bugfix\>/\<issue-number\>-\<short-description\>

If an issue does not exist for the improvement you would like to make, please create one. Once work is complete, create a pull request to have the branch merged into `master`.
