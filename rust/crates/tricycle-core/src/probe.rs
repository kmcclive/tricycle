//! ffprobe JSON parsing and media inspection.
//!
//! [`parse_ffprobe_json`] is pure and fully unit-testable;
//! [`inspect`] and [`inspect_with`] are the only functions in the crate that
//! spawn a process.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde::Deserialize;
use thiserror::Error;

use crate::media::{
    AudioStreamInfo, ColorInfo, DynamicRange, MediaInfo, SubtitleStreamInfo, VideoStreamInfo,
};

/// Errors produced while probing media.
#[derive(Debug, Error)]
pub enum ProbeError {
    /// ffprobe emitted something that is not valid JSON.
    #[error("invalid ffprobe JSON: {0}")]
    InvalidJson(#[from] serde_json::Error),
    /// The output contained neither streams nor a format section.
    #[error("ffprobe produced no media information")]
    EmptyOutput,
    /// ffprobe could not be started.
    #[error("failed to run ffprobe: {0}")]
    Io(#[from] std::io::Error),
    /// ffprobe ran but reported an error.
    #[error("ffprobe exited with status {status}: {stderr}")]
    FfprobeFailed { status: i32, stderr: String },
}

// ---------------------------------------------------------------------------
// Wire model
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
struct FfprobeOutput {
    #[serde(default)]
    streams: Vec<FfprobeStream>,
    #[serde(default)]
    format: Option<FfprobeFormat>,
}

#[derive(Debug, Default, Deserialize)]
struct FfprobeFormat {
    #[serde(default)]
    filename: Option<String>,
    #[serde(default)]
    format_name: Option<String>,
    #[serde(default)]
    format_long_name: Option<String>,
    #[serde(default, deserialize_with = "de_opt_seconds")]
    duration: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_u64")]
    size: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
struct FfprobeStream {
    #[serde(default, deserialize_with = "de_opt_u64")]
    index: Option<u64>,
    #[serde(default)]
    codec_name: Option<String>,
    #[serde(default)]
    codec_type: Option<String>,
    #[serde(default)]
    codec_tag_string: Option<String>,
    #[serde(default)]
    width: Option<u64>,
    #[serde(default)]
    height: Option<u64>,
    #[serde(default)]
    pix_fmt: Option<String>,
    #[serde(default)]
    r_frame_rate: Option<String>,
    #[serde(default)]
    avg_frame_rate: Option<String>,
    #[serde(default)]
    sample_aspect_ratio: Option<String>,
    #[serde(default)]
    color_range: Option<String>,
    #[serde(default)]
    color_space: Option<String>,
    #[serde(default)]
    color_transfer: Option<String>,
    #[serde(default)]
    color_primaries: Option<String>,
    #[serde(default, deserialize_with = "de_opt_u64")]
    channels: Option<u64>,
    #[serde(default)]
    channel_layout: Option<String>,
    #[serde(default, deserialize_with = "de_opt_u64")]
    sample_rate: Option<u64>,
    #[serde(default, deserialize_with = "de_opt_u64")]
    bit_rate: Option<u64>,
    #[serde(default)]
    tags: Option<BTreeMap<String, String>>,
    #[serde(default)]
    disposition: Option<BTreeMap<String, i64>>,
    #[serde(default)]
    side_data_list: Option<Vec<FfprobeSideData>>,
}

#[derive(Debug, Default, Deserialize)]
struct FfprobeSideData {
    #[serde(default)]
    side_data_type: Option<String>,
}

/// Deserializes a number that ffprobe may encode as a JSON number or string.
fn de_opt_u64<'de, D>(deserializer: D) -> Result<Option<u64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum NumberOrString {
        Number(u64),
        Float(f64),
        String(String),
    }

    match Option::<NumberOrString>::deserialize(deserializer)? {
        None => Ok(None),
        Some(NumberOrString::Number(value)) => Ok(Some(value)),
        Some(NumberOrString::Float(value)) => Ok(Some(value.max(0.0) as u64)),
        Some(NumberOrString::String(value)) => {
            let value = value.trim();
            if value.is_empty() {
                Ok(None)
            } else {
                value
                    .parse::<u64>()
                    .map(Some)
                    .map_err(serde::de::Error::custom)
            }
        }
    }
}

/// Deserializes a duration in seconds that may be a number or a string.
fn de_opt_seconds<'de, D>(deserializer: D) -> Result<Option<f64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum NumberOrString {
        Number(f64),
        String(String),
    }

    match Option::<NumberOrString>::deserialize(deserializer)? {
        None => Ok(None),
        Some(NumberOrString::Number(value)) => Ok(Some(value)),
        Some(NumberOrString::String(value)) => {
            let value = value.trim();
            if value.is_empty() {
                Ok(None)
            } else {
                value
                    .parse::<f64>()
                    .map(Some)
                    .map_err(serde::de::Error::custom)
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------

/// Parses the JSON produced by
/// `ffprobe -print_format json -show_format -show_streams`.
pub fn parse_ffprobe_json(input: &str) -> Result<MediaInfo, ProbeError> {
    let output: FfprobeOutput = serde_json::from_str(input)?;

    if output.format.is_none() && output.streams.is_empty() {
        return Err(ProbeError::EmptyOutput);
    }

    let format = output.format.unwrap_or_default();

    let duration = format
        .duration
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
        .map(Duration::from_secs_f64)
        .unwrap_or_default();

    let mut media = MediaInfo {
        path: format.filename.map(Into::into).unwrap_or_default(),
        duration,
        format_name: format
            .format_name
            .or(format.format_long_name)
            .unwrap_or_default(),
        size_bytes: format.size.unwrap_or(0),
        ..MediaInfo::default()
    };

    for stream in &output.streams {
        match stream.codec_type.as_deref() {
            Some("video") => media.video.push(map_video(stream)),
            Some("audio") => media.audio.push(map_audio(stream)),
            Some("subtitle") => media.subtitles.push(map_subtitle(stream)),
            // Attachments, data streams and cover art are intentionally ignored.
            _ => {}
        }
    }

    Ok(media)
}

fn map_video(stream: &FfprobeStream) -> VideoStreamInfo {
    let color = ColorInfo {
        primaries: stream.color_primaries.clone(),
        transfer: stream.color_transfer.clone(),
        space: stream.color_space.clone(),
        range: stream.color_range.clone(),
    };

    let storage_width = stream.width.unwrap_or(0).min(u32::MAX as u64) as u32;
    let storage_height = stream.height.unwrap_or(0).min(u32::MAX as u64) as u32;

    let sample_aspect_ratio = stream
        .sample_aspect_ratio
        .as_deref()
        .and_then(parse_rational)
        .filter(|ratio| *ratio > 0.0);

    let width = match sample_aspect_ratio {
        Some(ratio) => (storage_width as f64 * ratio).round() as u32,
        None => storage_width,
    };

    let frame_rate = stream
        .avg_frame_rate
        .as_deref()
        .and_then(parse_rational)
        .filter(|rate| *rate > 0.0)
        .or_else(|| {
            stream
                .r_frame_rate
                .as_deref()
                .and_then(parse_rational)
                .filter(|rate| *rate > 0.0)
        })
        .unwrap_or(0.0);

    VideoStreamInfo {
        index: stream.index.unwrap_or(0).min(u32::MAX as u64) as u32,
        codec: stream
            .codec_name
            .clone()
            .unwrap_or_else(|| "unknown".into()),
        width,
        height: storage_height,
        storage_width,
        storage_height,
        frame_rate,
        bit_depth: bit_depth_from_pixel_format(stream.pix_fmt.as_deref()),
        pixel_format: stream.pix_fmt.clone(),
        dynamic_range: classify_dynamic_range(stream, &color),
        color,
    }
}

fn map_audio(stream: &FfprobeStream) -> AudioStreamInfo {
    AudioStreamInfo {
        index: stream.index.unwrap_or(0).min(u32::MAX as u64) as u32,
        codec: stream
            .codec_name
            .clone()
            .unwrap_or_else(|| "unknown".into()),
        channels: stream.channels.unwrap_or(0).min(u32::MAX as u64) as u32,
        channel_layout: stream.channel_layout.clone(),
        sample_rate: stream.sample_rate.unwrap_or(0).min(u32::MAX as u64) as u32,
        bit_rate: stream.bit_rate,
        language: stream
            .tags
            .as_ref()
            .and_then(|tags| tags.get("language").cloned()),
    }
}

fn map_subtitle(stream: &FfprobeStream) -> SubtitleStreamInfo {
    let codec = stream
        .codec_name
        .clone()
        .unwrap_or_else(|| "unknown".into());

    SubtitleStreamInfo {
        index: stream.index.unwrap_or(0).min(u32::MAX as u64) as u32,
        text_based: is_text_subtitle(&codec),
        codec,
        language: stream
            .tags
            .as_ref()
            .and_then(|tags| tags.get("language").cloned()),
        forced: stream
            .disposition
            .as_ref()
            .and_then(|disposition| disposition.get("forced"))
            .is_some_and(|value| *value != 0),
    }
}

/// Bitmap subtitle codecs cannot be converted to text.
fn is_text_subtitle(codec: &str) -> bool {
    !matches!(
        codec.to_ascii_lowercase().as_str(),
        "dvb_subtitle" | "dvd_subtitle" | "hdmv_pgs_subtitle" | "xsub" | "dvb_teletext"
    )
}

fn classify_dynamic_range(stream: &FfprobeStream, color: &ColorInfo) -> DynamicRange {
    let codec_tag = stream
        .codec_tag_string
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();

    let has_dolby_vision_side_data = stream
        .side_data_list
        .as_deref()
        .unwrap_or_default()
        .iter()
        .filter_map(|data| data.side_data_type.as_deref())
        .any(|kind| {
            let kind = kind.to_ascii_lowercase();
            kind.contains("dovi") || kind.contains("dolby vision")
        });

    if codec_tag.starts_with("dv") || has_dolby_vision_side_data {
        return DynamicRange::DolbyVision;
    }

    match color.transfer.as_deref() {
        Some(transfer) => match normalize_color(transfer).as_str() {
            "smpte2084" | "pq" => DynamicRange::Hdr10,
            "aribstdb67" | "hlg" => DynamicRange::Hlg,
            _ => DynamicRange::Sdr,
        },
        // No transfer function: wide primaries mean ambiguous HDR metadata,
        // otherwise assume SDR.
        None if color.primaries.is_some() => DynamicRange::Unknown,
        None => DynamicRange::Sdr,
    }
}

/// Extracts the bit depth from an ffmpeg pixel format such as `yuv420p10le`.
fn bit_depth_from_pixel_format(pixel_format: Option<&str>) -> u8 {
    let Some(pixel_format) = pixel_format else {
        return 8;
    };
    let format = pixel_format.to_ascii_lowercase();

    // Planar 10/12/16-bit formats are named pNN, e.g. yuv420p10le.
    for (marker, depth) in [
        ("p16", 16),
        ("p14", 14),
        ("p12", 12),
        ("p10", 10),
        ("p9", 9),
    ] {
        if format.contains(marker) {
            return depth;
        }
    }

    // Semi-planar formats such as p010le / p016le use a three digit suffix.
    if format.starts_with("p0")
        && format.len() >= 4
        && let Ok(depth) = format[1..4].parse::<u8>()
    {
        return depth;
    }

    8
}

/// Parses `"num/den"` or `"num:den"` and returns `num / den`.
fn parse_rational(value: &str) -> Option<f64> {
    let (numerator, denominator) = value
        .split_once(['/', ':'])
        .map(|(numerator, denominator)| (numerator.trim(), denominator.trim()))?;
    let numerator: f64 = numerator.parse().ok()?;
    let denominator: f64 = denominator.parse().ok()?;
    if denominator == 0.0 {
        return None;
    }
    Some(numerator / denominator)
}

fn normalize_color(value: &str) -> String {
    value
        .trim()
        .to_ascii_lowercase()
        .replace(['.', '-', '_', ' '], "")
}

// ---------------------------------------------------------------------------
// Inspection
// ---------------------------------------------------------------------------

/// Runs ffprobe on `path` and parses the result.
///
/// ffprobe must be available on `PATH`; a missing binary surfaces as
/// [`ProbeError::Io`].
pub fn inspect(path: &Path) -> Result<MediaInfo, ProbeError> {
    inspect_with(path, Path::new("ffprobe"))
}

/// Inspects `path` with an explicit `ffprobe` executable.
pub fn inspect_with(path: &Path, ffprobe: &Path) -> Result<MediaInfo, ProbeError> {
    let output = Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
            "-i",
        ])
        .arg(path)
        .output()?;

    if !output.status.success() {
        return Err(ProbeError::FfprobeFailed {
            status: output.status.code().unwrap_or(-1),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut media = parse_ffprobe_json(&stdout)?;
    media.path = path.to_path_buf();
    Ok(media)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    const HDR_MKV: &str = r#"
    {
        "streams": [
            {
                "index": 0,
                "codec_name": "hevc",
                "codec_long_name": "H.265 / HEVC",
                "codec_type": "video",
                "width": 3840,
                "height": 2160,
                "pix_fmt": "yuv420p10le",
                "sample_aspect_ratio": "1:1",
                "r_frame_rate": "24000/1001",
                "avg_frame_rate": "24000/1001",
                "color_range": "tv",
                "color_space": "bt2020nc",
                "color_transfer": "smpte2084",
                "color_primaries": "bt2020",
                "tags": { "language": "eng" }
            },
            {
                "index": 1,
                "codec_name": "dts",
                "codec_type": "audio",
                "channels": 6,
                "channel_layout": "5.1(side)",
                "sample_rate": "48000",
                "bit_rate": "1536000",
                "tags": { "language": "eng" }
            },
            {
                "index": 2,
                "codec_name": "hdmv_pgs_subtitle",
                "codec_type": "subtitle",
                "tags": { "language": "eng" },
                "disposition": { "default": 0, "forced": 0 }
            }
        ],
        "format": {
            "filename": "/movies/example.mkv",
            "nb_streams": 3,
            "format_name": "matroska,webm",
            "format_long_name": "Matroska / WebM",
            "start_time": "0.000000",
            "duration": "3186.808000",
            "size": "12345678",
            "bit_rate": "30999",
            "probe_score": 100
        }
    }
    "#;

    const SDR_MP4: &str = r#"
    {
        "streams": [
            {
                "index": 0,
                "codec_name": "h264",
                "codec_type": "video",
                "width": 1920,
                "height": 1080,
                "pix_fmt": "yuv420p",
                "sample_aspect_ratio": "1:1",
                "avg_frame_rate": "30000/1001",
                "color_range": "tv",
                "color_space": "bt709",
                "color_transfer": "bt709",
                "color_primaries": "bt709"
            },
            {
                "index": 1,
                "codec_name": "aac",
                "codec_type": "audio",
                "channels": 2,
                "sample_rate": 44100,
                "tags": { "language": "fra" }
            },
            {
                "index": 2,
                "codec_name": "mov_text",
                "codec_type": "subtitle",
                "disposition": { "forced": 1 }
            }
        ],
        "format": {
            "filename": "movie.mp4",
            "format_name": "mov,mp4,m4a,3gp,3g2,mj2",
            "duration": "1597.654000",
            "size": "987654321"
        }
    }
    "#;

    #[test]
    fn parses_hdr_mkv() {
        let media = parse_ffprobe_json(HDR_MKV).unwrap();

        assert_eq!(media.path, PathBuf::from("/movies/example.mkv"));
        assert_eq!(media.format_name, "matroska,webm");
        assert_eq!(media.duration, Duration::from_secs_f64(3186.808));
        assert_eq!(media.size_bytes, 12_345_678);

        assert_eq!(media.video.len(), 1);
        let video = &media.video[0];
        assert_eq!(video.index, 0);
        assert_eq!(video.codec, "hevc");
        assert_eq!((video.width, video.height), (3840, 2160));
        assert_eq!((video.storage_width, video.storage_height), (3840, 2160));
        assert!((video.frame_rate - 23.976_023_976).abs() < 1e-6);
        assert_eq!(video.bit_depth, 10);
        assert_eq!(video.dynamic_range, DynamicRange::Hdr10);
        assert!(video.is_hdr());
        assert_eq!(video.color.primaries.as_deref(), Some("bt2020"));
        assert_eq!(video.color.range.as_deref(), Some("tv"));
        assert!(media.warnings().is_empty());

        assert_eq!(media.audio.len(), 1);
        let audio = &media.audio[0];
        assert_eq!(audio.channels, 6);
        assert_eq!(audio.sample_rate, 48_000);
        assert_eq!(audio.bit_rate, Some(1_536_000));
        assert_eq!(audio.language.as_deref(), Some("eng"));

        assert_eq!(media.subtitles.len(), 1);
        assert!(!media.subtitles[0].text_based);
        assert!(media.subtitles[0].is_graphic());
    }

    #[test]
    fn parses_sdr_mp4_with_numeric_and_string_fields() {
        let media = parse_ffprobe_json(SDR_MP4).unwrap();

        assert_eq!(media.path, PathBuf::from("movie.mp4"));
        assert_eq!(media.audio[0].sample_rate, 44_100);
        assert_eq!(media.audio[0].language.as_deref(), Some("fra"));
        assert!(media.subtitles[0].forced);
        assert!(media.subtitles[0].text_based);
        assert_eq!(media.video[0].dynamic_range, DynamicRange::Sdr);
        assert_eq!(media.video[0].bit_depth, 8);
    }

    #[test]
    fn corrects_width_from_sample_aspect_ratio() {
        let json = r#"
        {
            "streams": [{
                "index": 0,
                "codec_name": "mpeg2video",
                "codec_type": "video",
                "width": 720,
                "height": 480,
                "sample_aspect_ratio": "8:9",
                "pix_fmt": "yuv420p"
            }],
            "format": { "format_name": "mpeg", "duration": "10.0" }
        }
        "#;

        let media = parse_ffprobe_json(json).unwrap();
        assert_eq!(media.video[0].storage_width, 720);
        assert_eq!(media.video[0].width, 640);
        assert_eq!(media.video[0].height, 480);
    }

    #[test]
    fn wide_gamut_without_hdr_is_warned_about() {
        let json = r#"
        {
            "streams": [{
                "index": 0,
                "codec_name": "hevc",
                "codec_type": "video",
                "width": 3840,
                "height": 2160,
                "pix_fmt": "yuv420p10le",
                "color_primaries": "bt2020"
            }],
            "format": { "format_name": "matroska", "duration": "60" }
        }
        "#;

        let media = parse_ffprobe_json(json).unwrap();
        assert_eq!(media.video[0].dynamic_range, DynamicRange::Unknown);
        let warnings = media.warnings();
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].code(), "wide_gamut_without_hdr");
    }

    #[test]
    fn detects_hlg_and_dolby_vision() {
        let hlg = r#"
        {
            "streams": [{
                "index": 0, "codec_name": "hevc", "codec_type": "video",
                "width": 1920, "height": 1080,
                "color_transfer": "arib-std-b67", "color_primaries": "bt2020"
            }],
            "format": { "duration": "5" }
        }
        "#;
        let media = parse_ffprobe_json(hlg).unwrap();
        assert_eq!(media.video[0].dynamic_range, DynamicRange::Hlg);

        let dovi = r#"
        {
            "streams": [{
                "index": 0, "codec_name": "hevc", "codec_type": "video",
                "width": 1920, "height": 1080, "codec_tag_string": "dvh1",
                "color_transfer": "smpte2084", "color_primaries": "bt2020"
            }],
            "format": { "duration": "5" }
        }
        "#;
        let media = parse_ffprobe_json(dovi).unwrap();
        assert_eq!(media.video[0].dynamic_range, DynamicRange::DolbyVision);

        let dovi_side_data = r#"
        {
            "streams": [{
                "index": 0, "codec_name": "hevc", "codec_type": "video",
                "width": 1920, "height": 1080,
                "side_data_list": [{ "side_data_type": "DOVI configuration record" }]
            }],
            "format": { "duration": "5" }
        }
        "#;
        let media = parse_ffprobe_json(dovi_side_data).unwrap();
        assert_eq!(media.video[0].dynamic_range, DynamicRange::DolbyVision);
    }

    #[test]
    fn falls_back_to_r_frame_rate() {
        let json = r#"
        {
            "streams": [{
                "index": 0, "codec_name": "h264", "codec_type": "video",
                "width": 640, "height": 480,
                "avg_frame_rate": "0/0", "r_frame_rate": "25/1"
            }],
            "format": { "duration": "5" }
        }
        "#;
        let media = parse_ffprobe_json(json).unwrap();
        assert_eq!(media.video[0].frame_rate, 25.0);
    }

    #[test]
    fn handles_semi_planar_pixel_formats() {
        assert_eq!(bit_depth_from_pixel_format(Some("p010le")), 10);
        assert_eq!(bit_depth_from_pixel_format(Some("p016le")), 16);
        assert_eq!(bit_depth_from_pixel_format(Some("yuv420p12le")), 12);
        assert_eq!(bit_depth_from_pixel_format(Some("yuv420p")), 8);
        assert_eq!(bit_depth_from_pixel_format(Some("nv12")), 8);
        assert_eq!(bit_depth_from_pixel_format(None), 8);
    }

    #[test]
    fn rejects_invalid_json() {
        assert!(matches!(
            parse_ffprobe_json("not json"),
            Err(ProbeError::InvalidJson(_))
        ));
    }

    #[test]
    fn rejects_empty_output() {
        assert!(matches!(
            parse_ffprobe_json("{}"),
            Err(ProbeError::EmptyOutput)
        ));
        assert!(matches!(
            parse_ffprobe_json(r#"{"streams":[]}"#),
            Err(ProbeError::EmptyOutput)
        ));
    }

    #[test]
    fn tolerates_streams_without_format() {
        let json = r#"
        {
            "streams": [{
                "index": 3, "codec_name": "aac", "codec_type": "audio",
                "channels": 2, "sample_rate": "44100"
            }]
        }
        "#;
        let media = parse_ffprobe_json(json).unwrap();
        assert_eq!(media.duration, Duration::ZERO);
        assert_eq!(media.format_name, "");
        assert_eq!(media.audio[0].index, 3);
    }

    #[test]
    fn ignores_non_media_streams() {
        let json = r#"
        {
            "streams": [
                { "index": 0, "codec_type": "attachment", "codec_name": "ttf" },
                { "index": 1, "codec_type": "data", "codec_name": "bin_data" },
                { "index": 2, "codec_name": "mjpeg", "codec_type": "video", "width": 600, "height": 600 }
            ],
            "format": { "format_name": "matroska", "duration": "1" }
        }
        "#;
        let media = parse_ffprobe_json(json).unwrap();
        assert_eq!(media.video.len(), 1);
        assert!(media.audio.is_empty());
        assert!(media.subtitles.is_empty());
    }

    #[test]
    fn parse_rational_handles_bad_input() {
        assert_eq!(parse_rational("24000/1001"), Some(24000.0 / 1001.0));
        assert_eq!(parse_rational("25:1"), Some(25.0));
        assert_eq!(parse_rational("0/0"), None);
        assert_eq!(parse_rational("garbage"), None);
        assert_eq!(parse_rational("1/0"), None);
    }

    #[test]
    fn inspect_with_a_missing_ffprobe_is_an_io_error() {
        let missing = if cfg!(windows) {
            Path::new("definitely-not-ffprobe.exe")
        } else {
            Path::new("definitely-not-ffprobe")
        };
        let error = inspect_with(Path::new("movie.mkv"), missing).unwrap_err();
        assert!(matches!(error, ProbeError::Io(_)), "got {error:?}");
    }
}
