//! Black-bar detection with ffmpeg's `cropdetect` filter.
//!
//! This is the first pass of the two-pass crop flow: run [`detect_crop`], then
//! build the transcode with [`crate::config::CropConfig::Detected`].

use std::path::Path;
use std::process::{Command, Stdio};

use thiserror::Error;

use crate::media::CropParameters;

/// The cropdetect filter used by the detector: skip 24 pixels, round to 16,
/// limit 0 (no early stop).
pub const CROPDETECT_FILTER: &str = "cropdetect=24:16:0";

/// Errors produced while detecting crop.
#[derive(Debug, Error)]
pub enum DetectError {
    /// ffmpeg could not be started.
    #[error("could not run ffmpeg: {0}")]
    Spawn(#[source] std::io::Error),
    /// ffmpeg ran but produced neither crop data nor a successful exit.
    #[error("ffmpeg exited with status {status} while detecting crop: {stderr_tail}")]
    Failed { status: i32, stderr_tail: String },
}

/// Parses the last `crop=w:h:x:y` from cropdetect stderr and converts it into
/// per-edge padding.
///
/// `dimensions` are the decoded (storage) frame dimensions.
pub fn parse_cropdetect_output(stderr: &str, dimensions: (u32, u32)) -> Option<CropParameters> {
    stderr
        .lines()
        .rev()
        .find_map(|line| parse_cropdetect_line(line, dimensions))
}

fn parse_cropdetect_line(
    line: &str,
    (source_width, source_height): (u32, u32),
) -> Option<CropParameters> {
    let start = line.rfind("crop=")? + "crop=".len();
    let token = line[start..].split_whitespace().next()?;

    let mut parts = token.split(':');
    let width: u32 = parts.next()?.parse().ok()?;
    let height: u32 = parts.next()?.parse().ok()?;
    let x: u32 = parts.next()?.parse().ok()?;
    let y: u32 = parts.next()?.parse().ok()?;

    if parts.next().is_some() || width == 0 || height == 0 {
        return None;
    }

    Some(CropParameters::from_crop(
        width,
        height,
        x,
        y,
        source_width,
        source_height,
    ))
}

/// Runs ffmpeg's cropdetect filter on `input` and returns the detected
/// padding.
///
/// `dimensions` are the decoded (storage) frame dimensions; they are needed to
/// turn the detected crop rectangle into per-edge padding.
pub fn detect_crop(
    input: &Path,
    dimensions: (u32, u32),
    ffmpeg: &Path,
) -> Result<Option<CropParameters>, DetectError> {
    let output = Command::new(ffmpeg)
        .args(["-hide_banner", "-nostdin", "-i"])
        .arg(input)
        .args([
            "-vf",
            CROPDETECT_FILTER,
            "-frames:v",
            "100",
            "-f",
            "null",
            "-",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(DetectError::Spawn)?;

    let stderr = String::from_utf8_lossy(&output.stderr);
    let detected = parse_cropdetect_output(&stderr, dimensions);

    if detected.is_none() && !output.status.success() {
        return Err(DetectError::Failed {
            status: output.status.code().unwrap_or(-1),
            stderr_tail: stderr_tail(&stderr),
        });
    }

    Ok(detected)
}

fn stderr_tail(stderr: &str) -> String {
    let lines: Vec<&str> = stderr.lines().collect();
    lines[lines.len().saturating_sub(5)..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUTPUT: &str = "\
ffmpeg version 7.1 Copyright (c) 2000-2024 the FFmpeg developers
Input #0, matroska,webm, from 'movie.mkv':
  Duration: 00:53:06.81, start: 0.000000, bitrate: 30999 kb/s
  Stream #0:0: Video: hevc (Main 10), yuv420p10le(tv, bt2020nc/bt2020/smpte2084), 3840x2160, 23.98 fps
Stream mapping:
  Stream #0:0 -> #0:0 (hevc (native) -> wrapped_avframe (native))
[Parsed_cropdetect_0 @ 000001] x1:0 x2:3839 y1:0 y2:2159 w:3840 h:2160 x:0 y:0 pts:0 t:0.00 crop=3840:2160:0:0
[Parsed_cropdetect_0 @ 000001] x1:0 x2:3839 y1:139 y2:2019 w:3840 h:1880 x:0 y:140 pts:100 t:0.04 crop=3840:1880:0:140
[Parsed_cropdetect_0 @ 000001] x1:0 x2:3839 y1:139 y2:2019 w:3840 h:1880 x:0 y:140 pts:200 t:0.08 crop=3840:1880:0:140
";

    #[test]
    fn parses_the_last_crop_rectangle() {
        let parameters = parse_cropdetect_output(OUTPUT, (3840, 2160)).unwrap();
        assert_eq!(
            parameters,
            CropParameters {
                top: 140,
                right: 0,
                bottom: 140,
                left: 0,
            }
        );
        assert_eq!(
            parameters.to_crop_filter(3840, 2160),
            "crop=3840:1880:0:140"
        );
    }

    #[test]
    fn parses_pillarbox_padding() {
        let stderr = "[Parsed_cropdetect_0 @ 0] x1:60 x2:1859 y1:0 y2:1079 w:1800 h:1080 x:60 y:0 crop=1800:1080:60:0";
        let parameters = parse_cropdetect_output(stderr, (1920, 1080)).unwrap();
        assert_eq!(
            parameters,
            CropParameters {
                top: 0,
                right: 60,
                bottom: 0,
                left: 60,
            }
        );
    }

    #[test]
    fn returns_none_without_crop_data() {
        assert_eq!(parse_cropdetect_output("", (1920, 1080)), None);
        assert_eq!(
            parse_cropdetect_output(
                "Stream #0:0 -> #0:0 (hevc -> wrapped_avframe)",
                (1920, 1080)
            ),
            None
        );
    }

    #[test]
    fn rejects_malformed_crop_tokens() {
        for line in [
            "crop=1920:1080:0",
            "crop=foo:1080:0:0",
            "crop=0:1080:0:0",
            "crop=1920:0:0:0",
            "crop=1920:1080:0:0:extra",
        ] {
            assert_eq!(parse_cropdetect_output(line, (1920, 1080)), None, "{line}");
        }
    }

    #[test]
    fn detect_crop_reports_a_missing_ffmpeg() {
        let error = detect_crop(
            Path::new("movie.mkv"),
            (1920, 1080),
            Path::new("tricycle-no-such-ffmpeg"),
        )
        .unwrap_err();

        assert!(matches!(error, DetectError::Spawn(_)));
        assert!(error.to_string().contains("could not run ffmpeg"));
    }
}
