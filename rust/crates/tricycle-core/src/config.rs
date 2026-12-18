//! User-facing transcode configuration: codecs, containers, rate control,
//! crop/scale/denoise/tone-map settings and the trim range.

use std::fmt;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::media::{CropParameters, duration_serde};

/// Output video codec.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VideoCodec {
    /// H.264 / AVC.
    #[default]
    Avc,
    /// H.265 / HEVC.
    Hevc,
}

impl VideoCodec {
    /// The software encoder for this codec.
    pub fn software_encoder(self) -> &'static str {
        match self {
            Self::Avc => "libx264",
            Self::Hevc => "libx265",
        }
    }

    /// A short human readable label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Avc => "H.264",
            Self::Hevc => "H.265",
        }
    }
}

impl fmt::Display for VideoCodec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Output audio codec.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioCodec {
    /// AAC.
    #[default]
    Aac,
    /// Dolby Digital (AC-3).
    Ac3,
    /// Dolby TrueHD.
    TrueHd,
    /// DTS core.
    Dts,
    /// DTS-HD (encoded as DTS core by ffmpeg).
    DtsHd,
    /// Pass the source stream through untouched.
    Copy,
}

impl AudioCodec {
    /// The ffmpeg encoder name.
    pub fn encoder_name(self) -> &'static str {
        match self {
            Self::Aac => "aac",
            Self::Ac3 => "ac3",
            Self::TrueHd => "truehd",
            Self::Dts | Self::DtsHd => "dca",
            Self::Copy => "copy",
        }
    }

    /// Whether a bitrate makes sense for this codec.
    pub fn supports_bitrate(self) -> bool {
        matches!(self, Self::Aac | Self::Ac3 | Self::Dts | Self::DtsHd)
    }

    /// Whether this codec is lossless or a pass-through.
    pub fn is_lossless(self) -> bool {
        matches!(self, Self::TrueHd | Self::Copy)
    }

    /// A short human readable label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Aac => "AAC",
            Self::Ac3 => "AC-3",
            Self::TrueHd => "TrueHD",
            Self::Dts => "DTS",
            Self::DtsHd => "DTS-HD",
            Self::Copy => "Copy",
        }
    }
}

impl fmt::Display for AudioCodec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Output container format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ContainerFormat {
    /// MPEG-4 Part 14.
    Mp4,
    /// Matroska.
    #[default]
    Mkv,
}

impl ContainerFormat {
    /// The ffmpeg muxer name.
    pub fn muxer_name(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Mkv => "matroska",
        }
    }

    /// The canonical file extension (without the dot).
    pub fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Mkv => "mkv",
        }
    }

    /// The subtitle codec used when copying subtitle streams into this
    /// container.
    pub fn subtitle_codec(self) -> &'static str {
        match self {
            Self::Mp4 => "mov_text",
            Self::Mkv => "copy",
        }
    }

    /// Infers the container from a file extension (case-insensitive).
    pub fn from_extension(extension: &str) -> Option<Self> {
        match extension
            .trim_start_matches('.')
            .to_ascii_lowercase()
            .as_str()
        {
            "mp4" | "m4v" | "mov" | "m4a" => Some(Self::Mp4),
            "mkv" | "mka" | "webm" => Some(Self::Mkv),
            _ => None,
        }
    }

    /// Infers the container from a path's extension.
    pub fn from_path(path: &Path) -> Option<Self> {
        path.extension()
            .and_then(|extension| extension.to_str())
            .and_then(Self::from_extension)
    }
}

impl fmt::Display for ContainerFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Mp4 => f.write_str("MP4"),
            Self::Mkv => f.write_str("MKV"),
        }
    }
}

/// How the video encoder spends bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RateControl {
    /// Constant quality (0-51 for x264/x265, lower is better).
    Quality(u8),
    /// Average bitrate cap in kilobits per second (upstream issue #67).
    AverageBitrate(u32),
}

impl Default for RateControl {
    fn default() -> Self {
        Self::Quality(23)
    }
}

impl RateControl {
    /// The quality value, when using quality based rate control.
    pub fn quality(self) -> Option<u8> {
        match self {
            Self::Quality(quality) => Some(quality),
            Self::AverageBitrate(_) => None,
        }
    }

    /// The bitrate in kbps, when using bitrate based rate control.
    pub fn bitrate_kbps(self) -> Option<u32> {
        match self {
            Self::Quality(_) => None,
            Self::AverageBitrate(bitrate) => Some(bitrate),
        }
    }
}

/// The encoder speed/efficiency trade-off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EncoderPreset {
    Ultrafast,
    Superfast,
    Veryfast,
    Faster,
    Fast,
    #[default]
    Medium,
    Slow,
    Slower,
    Veryslow,
    Placebo,
}

impl EncoderPreset {
    /// The name understood by libx264/libx265 and the QSV encoders.
    pub fn ffmpeg_name(self) -> &'static str {
        match self {
            Self::Ultrafast => "ultrafast",
            Self::Superfast => "superfast",
            Self::Veryfast => "veryfast",
            Self::Faster => "faster",
            Self::Fast => "fast",
            Self::Medium => "medium",
            Self::Slow => "slow",
            Self::Slower => "slower",
            Self::Veryslow => "veryslow",
            Self::Placebo => "placebo",
        }
    }

    /// The equivalent NVENC preset (`p1` is fastest, `p7` is slowest).
    pub fn nvenc_name(self) -> &'static str {
        match self {
            Self::Ultrafast | Self::Superfast => "p1",
            Self::Veryfast => "p2",
            Self::Faster => "p3",
            Self::Fast => "p4",
            Self::Medium => "p5",
            Self::Slow => "p6",
            Self::Slower | Self::Veryslow | Self::Placebo => "p7",
        }
    }
}

/// Hardware acceleration to use for video encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HardwareAcceleration {
    /// Software encoding only.
    #[default]
    None,
    /// Use the best available encoder.
    Auto,
    /// NVIDIA NVENC.
    Nvenc,
    /// Intel Quick Sync.
    Qsv,
    /// Apple VideoToolbox.
    VideoToolbox,
}

impl HardwareAcceleration {
    /// A short human readable label.
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Auto => "Auto",
            Self::Nvenc => "NVENC",
            Self::Qsv => "Quick Sync",
            Self::VideoToolbox => "VideoToolbox",
        }
    }
}

impl fmt::Display for HardwareAcceleration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Target resolution for the scale filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Resolution {
    pub width: u32,
    pub height: u32,
}

impl Resolution {
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    /// The largest size that fits inside `self` while keeping the source
    /// aspect ratio (even dimensions).
    pub fn fit(self, source_width: u32, source_height: u32) -> (u32, u32) {
        if source_width == 0 || source_height == 0 {
            return (self.width & !1, self.height & !1);
        }

        let scale = (self.width as f64 / source_width as f64)
            .min(self.height as f64 / source_height as f64);

        let width = ((source_width as f64 * scale) as u32).max(2) & !1;
        let height = ((source_height as f64 * scale) as u32).max(2) & !1;

        (width, height)
    }
}

impl fmt::Display for Resolution {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}x{}", self.width, self.height)
    }
}

/// Cropping strategy.
///
/// Crop detection is a two-pass flow: when [`CropConfig::Auto`] is requested,
/// the caller runs [`crate::crop::detect_crop`] first and then builds the job
/// with [`CropConfig::Detected`] carrying the result. `Auto` itself emits no
/// crop filter because a single ffmpeg pass cannot know the bars in advance.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CropConfig {
    /// Detect black bars automatically (requires a separate detection pass).
    Auto,
    /// Do not crop.
    #[default]
    None,
    /// Crop explicit pixel amounts from every edge.
    Manual {
        top: u32,
        right: u32,
        bottom: u32,
        left: u32,
    },
    /// Center-crop to the given display aspect ratio.
    AspectRatio(f64),
    /// Crop using parameters produced by a previous `cropdetect` pass.
    Detected(CropParameters),
}

impl CropConfig {
    /// Whether this is an explicit manual crop.
    pub fn is_manual(self) -> bool {
        matches!(self, Self::Manual { .. })
    }

    /// Whether this is the auto-detection request marker.
    pub fn is_auto(self) -> bool {
        matches!(self, Self::Auto)
    }

    /// Whether a crop filter can be produced without a detection pass.
    pub fn produces_filter(self) -> bool {
        !matches!(self, Self::None | Self::Auto)
    }
}

/// Tone mapping strategy for high dynamic range or wide gamut sources.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToneMap {
    /// Leave the source colour space untouched.
    None,
    /// Tone map only when the output cannot represent the source (HDR into
    /// H.264, or wide gamut content without HDR metadata).
    #[default]
    Auto,
    /// Always tone map HDR/wide gamut content to BT.709 SDR.
    HdrToSdr,
}

/// Channel layout of an output audio track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioMixdown {
    Mono,
    #[default]
    Stereo,
    Surround51,
    Surround71,
}

impl AudioMixdown {
    /// The number of channels passed to ffmpeg's `-ac`.
    pub fn channel_count(self) -> u32 {
        match self {
            Self::Mono => 1,
            Self::Stereo => 2,
            Self::Surround51 => 6,
            Self::Surround71 => 8,
        }
    }

    /// A short human readable label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Mono => "Mono",
            Self::Stereo => "Stereo",
            Self::Surround51 => "5.1",
            Self::Surround71 => "7.1",
        }
    }
}

/// Quality/size trade-off for audio encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioQuality {
    Low,
    #[default]
    Medium,
    High,
    /// Let the encoder pick (lossless codecs).
    Lossless,
}

impl AudioQuality {
    /// The target bitrate in kbps, if this quality implies one.
    pub fn bitrate_kbps(self) -> Option<u32> {
        match self {
            Self::Low => Some(96),
            Self::Medium => Some(192),
            Self::High => Some(320),
            Self::Lossless => None,
        }
    }
}

/// Configuration for one output audio track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    /// Absolute source stream index to map.
    pub track_index: u32,
    pub codec: AudioCodec,
    pub mixdown: AudioMixdown,
    pub quality: AudioQuality,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            track_index: 0,
            codec: AudioCodec::Aac,
            mixdown: AudioMixdown::Stereo,
            quality: AudioQuality::Medium,
        }
    }
}

impl AudioConfig {
    pub fn new(track_index: u32, codec: AudioCodec) -> Self {
        Self {
            track_index,
            codec,
            ..Self::default()
        }
    }

    /// A pass-through copy of the given source track.
    pub fn copy(track_index: u32) -> Self {
        Self {
            track_index,
            codec: AudioCodec::Copy,
            ..Self::default()
        }
    }
}

/// What to do with subtitle streams.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleMode {
    /// Drop subtitles.
    #[default]
    None,
    /// Copy every subtitle stream.
    All,
    /// Add `-forced_subs_only` (upstream issue #107-adjacent legacy flag).
    ForcedOnly,
}

/// Subtitle configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SubtitleConfig {
    pub mode: SubtitleMode,
    /// Optional source subtitle stream index to burn into the video.
    ///
    /// Burn-in is not part of [`SubtitleMode`] because it needs a concrete
    /// stream index; when set, no subtitle streams are copied to the output.
    pub burn_in: Option<u32>,
}

impl SubtitleConfig {
    pub fn new(mode: SubtitleMode) -> Self {
        Self {
            mode,
            burn_in: None,
        }
    }

    /// Burn the given source subtitle stream into the video.
    pub fn burn(stream_index: u32) -> Self {
        Self {
            mode: SubtitleMode::None,
            burn_in: Some(stream_index),
        }
    }
}

impl From<SubtitleMode> for SubtitleConfig {
    fn from(mode: SubtitleMode) -> Self {
        Self::new(mode)
    }
}

/// The portion of the source to transcode (upstream issue #107).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Trim {
    #[serde(with = "duration_serde::option")]
    pub start: Option<Duration>,
    #[serde(with = "duration_serde::option")]
    pub end: Option<Duration>,
}

impl Trim {
    pub fn new(start: Option<Duration>, end: Option<Duration>) -> Self {
        Self { start, end }
    }

    /// Whether neither bound is set.
    pub fn is_empty(&self) -> bool {
        self.start.is_none() && self.end.is_none()
    }

    /// The length of the trimmed range when both bounds are known.
    pub fn duration(&self) -> Option<Duration> {
        match (self.start, self.end) {
            (Some(start), Some(end)) => Some(end.saturating_sub(start)),
            _ => None,
        }
    }
}

/// Video encoding configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoConfig {
    pub codec: VideoCodec,
    pub rate_control: RateControl,
    pub preset: EncoderPreset,
    pub resolution: Option<Resolution>,
    pub crop: CropConfig,
    pub denoise: bool,
    pub tone_map: ToneMap,
    pub hardware: HardwareAcceleration,
}

impl Default for VideoConfig {
    fn default() -> Self {
        Self {
            codec: VideoCodec::Avc,
            rate_control: RateControl::Quality(23),
            preset: EncoderPreset::Medium,
            resolution: None,
            crop: CropConfig::None,
            denoise: false,
            tone_map: ToneMap::Auto,
            hardware: HardwareAcceleration::None,
        }
    }
}

impl VideoConfig {
    /// The software encoder for the configured codec.
    pub fn software_encoder(&self) -> &'static str {
        self.codec.software_encoder()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codec_encoder_names() {
        assert_eq!(VideoCodec::Avc.software_encoder(), "libx264");
        assert_eq!(VideoCodec::Hevc.software_encoder(), "libx265");
        assert_eq!(AudioCodec::Aac.encoder_name(), "aac");
        assert_eq!(AudioCodec::Ac3.encoder_name(), "ac3");
        assert_eq!(AudioCodec::TrueHd.encoder_name(), "truehd");
        assert_eq!(AudioCodec::Dts.encoder_name(), "dca");
        assert_eq!(AudioCodec::Copy.encoder_name(), "copy");
        assert!(!AudioCodec::Copy.supports_bitrate());
        assert!(AudioCodec::Aac.supports_bitrate());
        assert!(AudioCodec::TrueHd.is_lossless());
    }

    #[test]
    fn container_inference() {
        assert_eq!(
            ContainerFormat::from_extension("MP4"),
            Some(ContainerFormat::Mp4)
        );
        assert_eq!(
            ContainerFormat::from_extension(".mkv"),
            Some(ContainerFormat::Mkv)
        );
        assert_eq!(ContainerFormat::from_extension("wav"), None);
        assert_eq!(
            ContainerFormat::from_path(Path::new("movie.m4v")),
            Some(ContainerFormat::Mp4)
        );
        assert_eq!(ContainerFormat::from_path(Path::new("movie")), None);
        assert_eq!(ContainerFormat::Mp4.muxer_name(), "mp4");
        assert_eq!(ContainerFormat::Mkv.muxer_name(), "matroska");
        assert_eq!(ContainerFormat::Mp4.subtitle_codec(), "mov_text");
        assert_eq!(ContainerFormat::Mkv.subtitle_codec(), "copy");
        assert_eq!(ContainerFormat::Mkv.to_string(), "MKV");
    }

    #[test]
    fn rate_control_accessors() {
        let quality = RateControl::Quality(19);
        assert_eq!(quality.quality(), Some(19));
        assert_eq!(quality.bitrate_kbps(), None);

        let bitrate = RateControl::AverageBitrate(5_000);
        assert_eq!(bitrate.quality(), None);
        assert_eq!(bitrate.bitrate_kbps(), Some(5_000));

        assert_eq!(RateControl::default(), RateControl::Quality(23));
    }

    #[test]
    fn preset_names() {
        assert_eq!(EncoderPreset::Medium.ffmpeg_name(), "medium");
        assert_eq!(EncoderPreset::Medium.nvenc_name(), "p5");
        assert_eq!(EncoderPreset::Ultrafast.nvenc_name(), "p1");
        assert_eq!(EncoderPreset::Placebo.nvenc_name(), "p7");
        assert_eq!(EncoderPreset::default(), EncoderPreset::Medium);
    }

    #[test]
    fn mixdown_channel_counts() {
        assert_eq!(AudioMixdown::Mono.channel_count(), 1);
        assert_eq!(AudioMixdown::Stereo.channel_count(), 2);
        assert_eq!(AudioMixdown::Surround51.channel_count(), 6);
        assert_eq!(AudioMixdown::Surround71.channel_count(), 8);
    }

    #[test]
    fn audio_quality_bitrates() {
        assert_eq!(AudioQuality::Low.bitrate_kbps(), Some(96));
        assert_eq!(AudioQuality::Medium.bitrate_kbps(), Some(192));
        assert_eq!(AudioQuality::High.bitrate_kbps(), Some(320));
        assert_eq!(AudioQuality::Lossless.bitrate_kbps(), None);
    }

    #[test]
    fn resolution_fit_preserves_aspect_ratio() {
        let (width, height) = Resolution::new(1920, 1080).fit(3840, 1600);
        assert_eq!((width, height), (1920, 800));

        let (width, height) = Resolution::new(1280, 720).fit(1920, 1080);
        assert_eq!((width, height), (1280, 720));

        let (width, height) = Resolution::new(640, 480).fit(0, 0);
        assert_eq!((width, height), (640, 480));
    }

    #[test]
    fn trim_duration() {
        let trim = Trim::new(Some(Duration::from_secs(10)), Some(Duration::from_secs(25)));
        assert_eq!(trim.duration(), Some(Duration::from_secs(15)));
        assert!(!trim.is_empty());

        let inverted = Trim::new(Some(Duration::from_secs(30)), Some(Duration::from_secs(10)));
        assert_eq!(inverted.duration(), Some(Duration::ZERO));

        assert!(Trim::default().is_empty());
        assert_eq!(Trim::default().duration(), None);
    }

    #[test]
    fn configs_roundtrip_through_json() {
        let config = VideoConfig {
            codec: VideoCodec::Hevc,
            rate_control: RateControl::AverageBitrate(8_000),
            preset: EncoderPreset::Slow,
            resolution: Some(Resolution::new(1920, 1080)),
            crop: CropConfig::Manual {
                top: 2,
                right: 4,
                bottom: 6,
                left: 8,
            },
            denoise: true,
            tone_map: ToneMap::HdrToSdr,
            hardware: HardwareAcceleration::Nvenc,
        };

        let json = serde_json::to_string(&config).unwrap();
        let parsed: VideoConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, config);

        // Missing fields fall back to defaults thanks to #[serde(default)].
        let partial: VideoConfig = serde_json::from_str(r#"{"codec":"hevc"}"#).unwrap();
        assert_eq!(partial.codec, VideoCodec::Hevc);
        assert_eq!(partial.rate_control, RateControl::Quality(23));
    }

    #[test]
    fn trim_roundtrips_through_json() {
        let trim = Trim::new(
            Some(Duration::from_millis(1_500)),
            Some(Duration::from_millis(9_000)),
        );
        let json = serde_json::to_string(&trim).unwrap();
        let parsed: Trim = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, trim);

        let empty: Trim = serde_json::from_str("{}").unwrap();
        assert!(empty.is_empty());
    }

    #[test]
    fn subtitle_config_helpers() {
        assert_eq!(
            SubtitleConfig::new(SubtitleMode::All).mode,
            SubtitleMode::All
        );
        let burned = SubtitleConfig::burn(3);
        assert_eq!(burned.burn_in, Some(3));
        assert_eq!(burned.mode, SubtitleMode::None);
        assert_eq!(
            SubtitleConfig::from(SubtitleMode::ForcedOnly).mode,
            SubtitleMode::ForcedOnly
        );
        assert_eq!(SubtitleConfig::default().mode, SubtitleMode::None);
    }

    #[test]
    fn defaults_are_sensible() {
        let video = VideoConfig::default();
        assert_eq!(video.codec, VideoCodec::Avc);
        assert_eq!(video.rate_control, RateControl::Quality(23));
        assert_eq!(video.preset, EncoderPreset::Medium);
        assert_eq!(video.crop, CropConfig::None);
        assert_eq!(video.tone_map, ToneMap::Auto);
        assert_eq!(video.hardware, HardwareAcceleration::None);

        let audio = AudioConfig::default();
        assert_eq!(audio.codec, AudioCodec::Aac);
        assert_eq!(audio.mixdown, AudioMixdown::Stereo);
        assert_eq!(AudioConfig::copy(2).codec, AudioCodec::Copy);
    }
}
