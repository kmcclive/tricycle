//! Media and stream metadata.
//!
//! These types are what [`crate::probe`] produces and what the rest of the
//! crate (and the UI) consumes. Everything is plain data: no ffmpeg types leak
//! through this module.

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Serialization helpers for [`Duration`] values.
///
/// `std::time::Duration` has no serde implementation, so durations are stored
/// as whole milliseconds in JSON. [`pub(crate)`] because `config` and `job`
/// reuse it.
pub(crate) mod duration_serde {
    use std::time::Duration;

    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &Duration, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u64(value.as_millis() as u64)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Duration, D::Error> {
        let millis = u64::deserialize(deserializer)?;
        Ok(Duration::from_millis(millis))
    }

    /// The same representation for `Option<Duration>`.
    pub mod option {
        use std::time::Duration;

        use serde::{Deserialize, Deserializer, Serializer};

        pub fn serialize<S: Serializer>(
            value: &Option<Duration>,
            serializer: S,
        ) -> Result<S::Ok, S::Error> {
            match value {
                Some(duration) => serializer.serialize_some(&(duration.as_millis() as u64)),
                None => serializer.serialize_none(),
            }
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(
            deserializer: D,
        ) -> Result<Option<Duration>, D::Error> {
            let millis = Option::<u64>::deserialize(deserializer)?;
            Ok(millis.map(Duration::from_millis))
        }
    }
}

/// Normalizes an ffmpeg colour name for tolerant comparisons.
///
/// ffmpeg is inconsistent about punctuation (`bt2020`, `bt.2020`, `BT-2020`),
/// so comparisons strip separators and lower-case the value.
fn normalize_color(value: &str) -> String {
    value
        .trim()
        .to_ascii_lowercase()
        .replace(['.', '-', '_', ' '], "")
}

/// The dynamic range carried by a video stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DynamicRange {
    /// Standard dynamic range.
    #[default]
    Sdr,
    /// HDR10 (PQ / SMPTE ST 2084 with static metadata).
    Hdr10,
    /// Hybrid Log-Gamma.
    Hlg,
    /// Dolby Vision.
    DolbyVision,
    /// Metadata was ambiguous or unsupported.
    Unknown,
}

impl DynamicRange {
    /// Whether this range is high dynamic range.
    pub fn is_hdr(self) -> bool {
        matches!(self, Self::Hdr10 | Self::Hlg | Self::DolbyVision)
    }

    /// A short human readable label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Sdr => "SDR",
            Self::Hdr10 => "HDR10",
            Self::Hlg => "HLG",
            Self::DolbyVision => "Dolby Vision",
            Self::Unknown => "Unknown",
        }
    }
}

impl fmt::Display for DynamicRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Colour primaries, transfer function, matrix and range of a video stream.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColorInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primaries: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transfer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<String>,
}

impl ColorInfo {
    /// Whether the primaries describe a gamut wider than BT.709.
    ///
    /// BT.2020 is the wide gamut used by UHD/HDR content; DCI-P3 and film are
    /// also wider than Rec. 709, so they are accepted as well.
    pub fn is_wide_gamut(&self) -> bool {
        self.primaries.as_deref().is_some_and(|primaries| {
            matches!(
                normalize_color(primaries).as_str(),
                "bt2020" | "smpte431" | "smpte432" | "film"
            )
        })
    }

    /// Whether the transfer function is an HDR one (PQ or HLG).
    pub fn has_hdr_transfer(&self) -> bool {
        self.transfer.as_deref().is_some_and(|transfer| {
            matches!(
                normalize_color(transfer).as_str(),
                "smpte2084" | "pq" | "aribstdb67" | "hlg"
            )
        })
    }
}

/// A decoded video stream.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct VideoStreamInfo {
    /// Absolute stream index inside the container.
    pub index: u32,
    /// ffprobe codec name, e.g. `hevc`.
    pub codec: String,
    /// Display width (storage width corrected by the sample aspect ratio).
    pub width: u32,
    /// Display height.
    pub height: u32,
    /// Coded width before aspect ratio correction.
    pub storage_width: u32,
    /// Coded height before aspect ratio correction.
    pub storage_height: u32,
    /// Average frame rate in frames per second.
    pub frame_rate: f64,
    /// Bits per component (8, 10, 12, 16 ...).
    pub bit_depth: u8,
    /// ffprobe pixel format, e.g. `yuv420p10le`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixel_format: Option<String>,
    /// Detected dynamic range.
    pub dynamic_range: DynamicRange,
    /// Colour metadata.
    pub color: ColorInfo,
}

impl VideoStreamInfo {
    /// Whether the stream carries any flavour of HDR.
    pub fn is_hdr(&self) -> bool {
        self.dynamic_range.is_hdr() || self.color.has_hdr_transfer()
    }

    /// Whether the stream is wide gamut but lacks HDR transfer metadata.
    pub fn is_wide_gamut_without_hdr(&self) -> bool {
        self.color.is_wide_gamut() && !self.color.has_hdr_transfer()
    }

    /// Human readable dimensions, e.g. `1920x1080`.
    pub fn dimensions(&self) -> String {
        format!("{}x{}", self.width, self.height)
    }
}

/// A decoded audio stream.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioStreamInfo {
    /// Absolute stream index inside the container.
    pub index: u32,
    /// ffprobe codec name, e.g. `aac`.
    pub codec: String,
    /// Number of channels.
    pub channels: u32,
    /// ffmpeg channel layout, e.g. `5.1(side)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_layout: Option<String>,
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Declared bit rate in bits per second, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bit_rate: Option<u64>,
    /// ISO 639 language tag, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}

/// A decoded subtitle stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleStreamInfo {
    /// Absolute stream index inside the container.
    pub index: u32,
    /// ffprobe codec name, e.g. `subrip`.
    pub codec: String,
    /// ISO 639 language tag, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Whether the stream is flagged as forced.
    pub forced: bool,
    /// Whether the stream is text (as opposed to bitmap subtitles).
    pub text_based: bool,
}

impl Default for SubtitleStreamInfo {
    fn default() -> Self {
        Self {
            index: 0,
            codec: String::new(),
            language: None,
            forced: false,
            text_based: true,
        }
    }
}

impl SubtitleStreamInfo {
    /// Whether this is a bitmap (graphic) subtitle stream.
    pub fn is_graphic(&self) -> bool {
        !self.text_based
    }
}

/// Pixel amounts to crop from each edge of a video frame.
///
/// Produced by [`crate::crop::detect_crop`] and consumed by
/// [`crate::config::CropConfig::Detected`]. All values are in decoded
/// (storage) pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct CropParameters {
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
    pub left: u32,
}

impl CropParameters {
    /// Converts a detected `crop=width:height:x:y` rectangle into padding.
    ///
    /// Edges are saturated at zero, so a rectangle larger than the frame does
    /// not underflow.
    pub fn from_crop(
        width: u32,
        height: u32,
        x: u32,
        y: u32,
        source_width: u32,
        source_height: u32,
    ) -> Self {
        Self {
            top: y,
            left: x,
            right: source_width.saturating_sub(x.saturating_add(width)),
            bottom: source_height.saturating_sub(y.saturating_add(height)),
        }
    }

    /// Cropped width for a frame of `source_width` pixels.
    pub fn width(&self, source_width: u32) -> u32 {
        source_width.saturating_sub(self.left.saturating_add(self.right))
    }

    /// Cropped height for a frame of `source_height` pixels.
    pub fn height(&self, source_height: u32) -> u32 {
        source_height.saturating_sub(self.top.saturating_add(self.bottom))
    }

    /// Whether nothing would be cropped.
    pub fn is_zero(&self) -> bool {
        *self == Self::default()
    }

    /// The equivalent ffmpeg `crop` filter expression.
    pub fn to_crop_filter(&self, source_width: u32, source_height: u32) -> String {
        format!(
            "crop={}:{}:{}:{}",
            self.width(source_width),
            self.height(source_height),
            self.left,
            self.top
        )
    }
}

/// A non-fatal problem detected while inspecting media.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaWarning {
    /// A stream declares a wide colour gamut but no HDR transfer function
    /// (upstream issue #101).
    WideGamutWithoutHdr { stream_index: u32 },
}

impl MediaWarning {
    /// A stable machine readable code for the warning.
    pub fn code(&self) -> &'static str {
        match self {
            Self::WideGamutWithoutHdr { .. } => "wide_gamut_without_hdr",
        }
    }
}

impl fmt::Display for MediaWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WideGamutWithoutHdr { stream_index } => write!(
                f,
                "video stream {stream_index} uses a wide colour gamut without HDR transfer metadata"
            ),
        }
    }
}

/// Everything known about one media file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MediaInfo {
    /// Path the information was collected from.
    pub path: PathBuf,
    #[serde(with = "duration_serde")]
    pub duration: Duration,
    /// Container name as reported by ffprobe, e.g. `matroska,webm`.
    pub format_name: String,
    /// File size in bytes.
    pub size_bytes: u64,
    #[serde(default)]
    pub video: Vec<VideoStreamInfo>,
    #[serde(default)]
    pub audio: Vec<AudioStreamInfo>,
    #[serde(default)]
    pub subtitles: Vec<SubtitleStreamInfo>,
}

impl MediaInfo {
    /// The first video stream, if any.
    pub fn primary_video(&self) -> Option<&VideoStreamInfo> {
        self.video.first()
    }

    /// The first audio stream, if any.
    pub fn primary_audio(&self) -> Option<&AudioStreamInfo> {
        self.audio.first()
    }

    /// Duration in seconds as an `f64`.
    pub fn duration_secs(&self) -> f64 {
        self.duration.as_secs_f64()
    }

    /// Non-fatal problems with this file (upstream issue #101 exposes wide
    /// gamut content without HDR metadata here).
    pub fn warnings(&self) -> Vec<MediaWarning> {
        self.video
            .iter()
            .filter(|stream| stream.is_wide_gamut_without_hdr())
            .map(|stream| MediaWarning::WideGamutWithoutHdr {
                stream_index: stream.index,
            })
            .collect()
    }

    /// Convenience predicate used by presets and the UI.
    pub fn is_hdr(&self) -> bool {
        self.video.iter().any(VideoStreamInfo::is_hdr)
    }

    /// Looks up an audio stream by absolute index.
    pub fn audio_stream(&self, index: u32) -> Option<&AudioStreamInfo> {
        self.audio.iter().find(|stream| stream.index == index)
    }

    /// Looks up a subtitle stream by absolute index.
    pub fn subtitle_stream(&self, index: u32) -> Option<&SubtitleStreamInfo> {
        self.subtitles.iter().find(|stream| stream.index == index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dynamic_range_classification() {
        assert!(!DynamicRange::Sdr.is_hdr());
        assert!(!DynamicRange::Unknown.is_hdr());
        assert!(DynamicRange::Hdr10.is_hdr());
        assert!(DynamicRange::Hlg.is_hdr());
        assert!(DynamicRange::DolbyVision.is_hdr());
        assert_eq!(DynamicRange::default(), DynamicRange::Sdr);
        assert_eq!(DynamicRange::Hdr10.to_string(), "HDR10");
    }

    #[test]
    fn color_info_detects_wide_gamut() {
        let bt2020 = ColorInfo {
            primaries: Some("bt2020".into()),
            ..ColorInfo::default()
        };
        assert!(bt2020.is_wide_gamut());

        let dotted = ColorInfo {
            primaries: Some("BT.2020".into()),
            ..ColorInfo::default()
        };
        assert!(dotted.is_wide_gamut());

        let bt709 = ColorInfo {
            primaries: Some("bt709".into()),
            ..ColorInfo::default()
        };
        assert!(!bt709.is_wide_gamut());
        assert!(!ColorInfo::default().is_wide_gamut());
    }

    #[test]
    fn color_info_detects_hdr_transfer() {
        for transfer in ["smpte2084", "PQ", "arib-std-b67", "HLG"] {
            let color = ColorInfo {
                transfer: Some(transfer.into()),
                ..ColorInfo::default()
            };
            assert!(color.has_hdr_transfer(), "{transfer} should be HDR");
        }
        let sdr = ColorInfo {
            transfer: Some("bt709".into()),
            ..ColorInfo::default()
        };
        assert!(!sdr.has_hdr_transfer());
        assert!(!ColorInfo::default().has_hdr_transfer());
    }

    #[test]
    fn wide_gamut_without_hdr_produces_warning() {
        let media = MediaInfo {
            video: vec![VideoStreamInfo {
                index: 2,
                color: ColorInfo {
                    primaries: Some("bt2020".into()),
                    ..ColorInfo::default()
                },
                ..VideoStreamInfo::default()
            }],
            ..MediaInfo::default()
        };

        let warnings = media.warnings();
        assert_eq!(
            warnings,
            vec![MediaWarning::WideGamutWithoutHdr { stream_index: 2 }]
        );
        assert_eq!(warnings[0].code(), "wide_gamut_without_hdr");
        assert!(warnings[0].to_string().contains("stream 2"));
    }

    #[test]
    fn wide_gamut_with_hdr_produces_no_warning() {
        let media = MediaInfo {
            video: vec![VideoStreamInfo {
                color: ColorInfo {
                    primaries: Some("bt2020".into()),
                    transfer: Some("smpte2084".into()),
                    ..ColorInfo::default()
                },
                dynamic_range: DynamicRange::Hdr10,
                ..VideoStreamInfo::default()
            }],
            ..MediaInfo::default()
        };

        assert!(media.warnings().is_empty());
        assert!(media.is_hdr());
    }

    #[test]
    fn crop_parameters_convert_to_a_crop_filter() {
        let parameters = CropParameters::from_crop(1920, 800, 0, 140, 1920, 1080);
        assert_eq!(
            parameters,
            CropParameters {
                top: 140,
                right: 0,
                bottom: 140,
                left: 0,
            }
        );
        assert_eq!(parameters.to_crop_filter(1920, 1080), "crop=1920:800:0:140");
        assert!(!parameters.is_zero());

        let pillarbox = CropParameters::from_crop(1800, 800, 60, 140, 1920, 1080);
        assert_eq!((pillarbox.left, pillarbox.right), (60, 60));
        assert_eq!(pillarbox.to_crop_filter(1920, 1080), "crop=1800:800:60:140");
    }

    #[test]
    fn crop_parameters_saturate_oversized_rectangles() {
        let parameters = CropParameters::from_crop(4000, 3000, 10, 20, 1920, 1080);
        assert_eq!((parameters.right, parameters.bottom), (0, 0));
        assert_eq!(parameters.width(1920), 1910);
        assert_eq!(parameters.height(1080), 1060);
        assert!(CropParameters::default().is_zero());
    }

    #[test]
    fn crop_parameters_roundtrip_through_json() {
        let parameters = CropParameters {
            top: 2,
            right: 4,
            bottom: 6,
            left: 8,
        };
        let json = serde_json::to_string(&parameters).unwrap();
        let parsed: CropParameters = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, parameters);

        let partial: CropParameters = serde_json::from_str(r#"{"top":3}"#).unwrap();
        assert_eq!(partial.top, 3);
        assert_eq!(partial.left, 0);
    }

    #[test]
    fn media_info_roundtrips_through_json() {
        let media = MediaInfo {
            path: PathBuf::from("/tmp/movie.mkv"),
            duration: Duration::from_millis(90_500),
            format_name: "matroska,webm".into(),
            size_bytes: 42,
            video: vec![VideoStreamInfo {
                index: 0,
                codec: "hevc".into(),
                width: 1920,
                height: 1080,
                storage_width: 1920,
                storage_height: 1080,
                frame_rate: 23.976,
                bit_depth: 10,
                pixel_format: Some("yuv420p10le".into()),
                dynamic_range: DynamicRange::Hdr10,
                color: ColorInfo {
                    primaries: Some("bt2020".into()),
                    transfer: Some("smpte2084".into()),
                    space: Some("bt2020nc".into()),
                    range: Some("tv".into()),
                },
            }],
            audio: vec![AudioStreamInfo {
                index: 1,
                codec: "dts".into(),
                channels: 6,
                channel_layout: Some("5.1(side)".into()),
                sample_rate: 48_000,
                bit_rate: Some(1_536_000),
                language: Some("eng".into()),
            }],
            subtitles: vec![SubtitleStreamInfo {
                index: 2,
                codec: "hdmv_pgs_subtitle".into(),
                language: Some("eng".into()),
                forced: false,
                text_based: false,
            }],
        };

        let json = serde_json::to_string(&media).unwrap();
        let parsed: MediaInfo = serde_json::from_str(&json).unwrap();

        assert_eq!(parsed, media);
        assert_eq!(parsed.duration, Duration::from_millis(90_500));
        assert_eq!(parsed.primary_video().unwrap().dimensions(), "1920x1080");
        assert_eq!(parsed.primary_audio().unwrap().channels, 6);
        assert!(parsed.subtitles[0].is_graphic());
        assert!(parsed.audio_stream(1).is_some());
        assert!(parsed.subtitle_stream(9).is_none());
    }
}
