# Upstream issue map

Status of every open issue in [kmcclive/tricycle](https://github.com/kmcclive/tricycle/issues)
as of the Rust + GPUI rewrite work. Three kinds of resolution are used:

* **Fixed (legacy)** - a change to the existing C# application.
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
| 71 | Intel QuickSync Hardware Acceleration | Encoder support in Rust; hardware not available here |
| 72 | NVENC Hardware Acceleration | Encoder support in Rust; hardware not available here |
| 73 | VideoToolbox Hardware Acceleration | Encoder support in Rust; macOS only |
| 82 | Windows installer doesn't perform clean updates | Fixed (legacy) |
| 85 | Source a whole folder | Implemented (Rust): `SourceSpec::Folder` |
| 88 | Debian-based Linux Support | Cross-platform Rust rewrite; not tested on Linux here |
| 101 | Wide colour gamut without HDR metadata | Implemented (Rust): detection, warning, automatic tone mapping |
| 102 | Blu-ray disc support | Partial (Rust): `BDMV/STREAM` sources expand to streams; no title/chapter selection |
| 103 | DVD support | Partial (Rust): `VIDEO_TS` sources expand to `.VOB` in disc order; no chapter retention |
| 104 | Add tagging | Fixed (legacy) and Implemented (Rust): `Metadata` |
| 107 | Adjust start and end times | Fixed (legacy) and Implemented (Rust): `Trim` |
| 116 | Remember last-used settings | Fixed (legacy) and Implemented (Rust): `AppSettings` |
| 117 | Content-based presets | Implemented (Rust): template match conditions + `recommend_preset` |
| 118 | Translate Tricycle to French | Implemented in the Rust UI (EN/FR); the legacy UI is still English-only |
| 134 | Upgrade target frameworks | Partially fixed: tests on net10.0, Windows app on .NET Framework 4.8; macOS host unchanged |
| 135 | Port Tricycle to React Native | Superseded by the Rust + GPUI rewrite |
| 145 | Portable Version | Implemented for the Rust app (`tricycle.portable` marker); the MSI is not portable |
| 147 | Templates are enabled before selecting a source | Fixed (legacy) |
| 148 | Linux Version? | Cross-platform Rust rewrite; not tested on Linux here |

The four open Dependabot pull requests (#141-#144, Newtonsoft.Json 12.0.2 ->
13.0.2) are addressed by the dependency bump in this branch.

## Details

### Windows / legacy application fixes

* **#82 - installer updates.** All assemblies are versioned from
  `Directory.Build.props`, the setup project is synced with
  `tools/Sync-SetupVersions.ps1`, `DetectNewerInstalledVersion` is enabled and
  the release process is documented in [`windows-release.md`](../windows-release.md).
  Windows Installer only replaces a file when its version is higher, which was
  the root cause of broken over-the-top installs.
* **#147 - template crash.** Template menu items are disabled until a valid
  source is selected (`IsTemplateActionsEnabled`) and applying a template with
  no source is a no-op instead of a `NullReferenceException`.
* **#67, #104, #107, #116** - bitrate cap, tag editor, trim range and last-used
  settings are implemented in the Xamarin.Forms UI and persisted in templates.
* **#134** - all test projects moved from netcoreapp2.1 to net10.0 and the
  Windows host from .NET Framework 4.6.1 to 4.8. `tools/build-windows.ps1`
  builds the WPF app with VS Build Tools plus a .NET 8 SDK.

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

* **#73** VideoToolbox needs macOS hardware/framework.
* **#88, #148** Linux packaging and support cannot be built or tested on this
  machine; the Rust code itself is platform-neutral and GPUI supports Linux.
* **#71, #72** the encoder selection is implemented and unit-tested, but no
  NVENC/QuickSync hardware is available in this environment.
* **#102, #103** the disc source expansion is implemented and tested with
  synthetic disc layouts, but not against a real disc or title playlist.
