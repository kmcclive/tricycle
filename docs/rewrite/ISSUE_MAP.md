# Upstream issue map

Status of every open issue in [kmcclive/tricycle](https://github.com/kmcclive/tricycle/issues)
as of the Rust + GPUI rewrite work. Three kinds of resolution are used:

* **Fixed (legacy)** - a change to the existing C# application. Those changes
  ship in a **separate pull request**, not in the Rust rewrite PR.
* **Implemented (Rust)** - the feature now exists in the Rust rewrite under
  [`rust/`](../rust/) (`tricycle-core`, `tricycle-cli`, `tricycle-gpui`).
* **Superseded / platform-limited** - the issue no longer applies, or cannot be
  verified from Windows.

## Table

| # | Title | Status |
| --- | --- | --- |
| 11 | Add queue | Implemented (Rust): `JobQueue`, `tricycle queue`, GPUI queue panel |
| 67 | Limit bitrate | Fixed (legacy) and Implemented (Rust): `RateControl::AverageBitrate` |
| 68 | Command-line Interface | Implemented (Rust): `tricycle` CLI |
| 69 | Pattern-based Source Selection | Implemented (Rust): `SourceSpec::Pattern` |
| 70 | Generalize HDR Support | Implemented (Rust): stream-level colour tags |
| 71 | Intel QuickSync Hardware Acceleration | Encoder support in Rust; no Intel GPU on this machine |
| 72 | NVENC Hardware Acceleration | Verified on Windows: real h264_nvenc/hevc_nvenc encodes (RTX 3080) |
| 73 | VideoToolbox Hardware Acceleration | Encoder support in Rust; macOS target cross-check for core/CLI passes, GPUI/VideoToolbox not testable here |
| 82 | Windows installer doesn't perform clean updates | Fixed (legacy) |
| 85 | Source a whole folder | Implemented (Rust): `SourceSpec::Folder` |
| 88 | Debian-based Linux Support | Verified on Linux (WSL Ubuntu): core/CLI tests and the GPUI app build and launch |
| 101 | Wide colour gamut without HDR metadata | Implemented (Rust): detection, warning, automatic tone mapping |
| 102 | Blu-ray disc support | Implemented (Rust): playlist titles, durations, chapters, and one concatenated job per title |
| 103 | DVD support | Implemented (Rust): title sets with chapters from the VTS IFO, transcoded as one concatenated job |
| 104 | Add tagging | Fixed (legacy) and Implemented (Rust): `Metadata` |
| 107 | Adjust start and end times | Fixed (legacy) and Implemented (Rust): `Trim` |
| 116 | Remember last-used settings | Fixed (legacy) and Implemented (Rust): `AppSettings` |
| 117 | Content-based presets | Implemented (Rust): template match conditions + `recommend_preset` |
| 118 | Translate Tricycle to French | Fixed (legacy) and Implemented (Rust): full EN/FR in both UIs |
| 134 | Upgrade target frameworks | Partially fixed: tests on net10.0, Windows app on .NET Framework 4.8; macOS host unchanged |
| 135 | Port Tricycle to React Native | Superseded by the Rust + GPUI rewrite |
| 145 | Portable Version | Implemented for the Rust app (`tricycle.portable` marker); the MSI is not portable |
| 147 | Templates are enabled before selecting a source | Fixed (legacy) |
| 148 | Linux Version? | Verified on Linux (WSL Ubuntu): core/CLI tests and the GPUI app build and launch |

The four open Dependabot pull requests (#141-#144, Newtonsoft.Json 12.0.2 ->
13.0.2) are addressed by the dependency bump in this branch.

## Details

### Windows / legacy application fixes

The C# fixes for #82, #147, #67, #104, #107, #116, #118 and #134 are shipped in
a separate pull request, together with the .NET Framework 4.8 retarget and the
dependency updates.

### Rust rewrite

The rewrite is split so the domain logic is testable without a UI:

* `tricycle-core` - ffprobe parsing, ffmpeg command generation, ffmpeg runner
  with progress parsing, crop detection, source expansion (file/folder/pattern/
  disc), presets, queue, settings (incl. portable mode), hardware encoder
  detection and EN/FR translations.
* `tricycle-cli` - `probe`, `plan`, `convert --progress`, `crop`, and a persisted
  `queue`.
* `tricycle-gpui` - the GPUI desktop app (source inspection, settings, queue,
  progress, language switch).

### Not verifiable from Windows

* **#73** VideoToolbox needs macOS hardware/framework. The core and CLI do
  cross-compile for `aarch64-apple-darwin` (`cargo check`), but the GPUI app
  and the actual VideoToolbox encoder cannot be exercised here.
* **#88, #148** are verified in WSL Ubuntu (core/CLI tests, GPUI build and
  launch under WSLg); Linux packaging (deb/rpm/Flatpak) is not produced yet.
* **#71** the QuickSync mapping is implemented and unit-tested, but this
  machine has no Intel GPU (ffmpeg lists the qsv encoders and then fails to
  initialize them; the UI surfaces that error).
* **#102, #103** disc parsing is tested with synthetic disc layouts (a
  generated Blu-ray `MPLS` playlist and DVD IFO fixtures), not against a
  physical disc.

## Verification log

Results reproduced on this Windows machine, on the final branch state:

| Check | Command | Result |
| --- | --- | --- |
| Rust core/CLI | `cargo test -p tricycle-core -p tricycle-cli` | 182 + 2 + 29 passed, 0 failed |
| Rust GPUI | `cargo test -p tricycle-gpui` | 36 passed, 1 ignored |
| Real ffmpeg test | `cargo test -p tricycle-gpui -- --ignored` | 1 passed (writes an output file) |
| Lints | `cargo clippy -p tricycle-core -p tricycle-cli --all-targets` | clean |
| Linux portability | `cargo check ... --target x86_64-unknown-linux-gnu` | exit 0 |
| Linux run (WSL) | `cargo test -p tricycle-core -p tricycle-cli -p tricycle-gpui` in Ubuntu 26.04 | 182 + 2 + 29 + 36 passed |
| Linux GPUI launch | `timeout 8 tricycle-gpui` under WSLg | still running when killed (exit 124), no stderr |
| macOS portability | `cargo check ... --target aarch64-apple-darwin` | exit 0 |
| Crop detection | `tricycle crop bars.mp4 --ffmpeg <ffmpeg> --json` | `{top:48,right:40,bottom:48,left:40}` |
| Real transcode | `tricycle convert ... --progress` | progress `0.00% -> 96.67%`, output written |
| NVENC hardware | `ffmpeg -c:v h264_nvenc` / `hevc_nvenc` on an RTX 3080 | both encodes produced valid H.264/HEVC |
| QuickSync | `ffmpeg -c:v h264_qsv` (no Intel GPU) | fails to initialize; surfaced as an error |
| Disc titles | `tricycle titles <synthetic BDMV>` | `00001: Blu-ray title 1 - 00:02:00.000 - 3 chapter(s)` at 0:00, 0:30, 1:30 |
| Multi-file title | `tricycle convert <VIDEO_TS> --title 01` (two 2 s segments) | planned as `concat:...VTS_01_1.VOB\|...VTS_01_2.VOB`, output duration 4.0 s |
| Folder/pattern source | `tricycle plan <folder>` and `tricycle plan '<folder>\*.mp4'` | both expand to a matching input and emit a command, exit 0 |
| GPUI launch | start `tricycle-gpui.exe` for 6 s | alive, window title `Tricycle` |

