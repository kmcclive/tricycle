//! A fully described transcode job and the ffmpeg command line it produces.
//!
//! Argument generation is deliberately deterministic: the same job always
//! produces the same [`Vec<String>`], which makes it easy to unit test and to
//! show a "dry run" in the UI or CLI.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::config::{
    AudioCodec, AudioConfig, ContainerFormat, CropConfig, RateControl, SubtitleConfig,
    SubtitleMode, Trim, VideoCodec, VideoConfig,
};
use crate::hardware::HardwareEncoder;
use crate::media::{DynamicRange, MediaInfo, VideoStreamInfo};

/// Identifier of a transcode job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct JobId(u64);

static NEXT_JOB_ID: AtomicU64 = AtomicU64::new(1);

impl JobId {
    /// Allocates a new process-unique id.
    pub fn next() -> Self {
        Self(NEXT_JOB_ID.fetch_add(1, Ordering::Relaxed))
    }

    /// Ensures ids allocated later by [`JobId::next`] are greater than `value`.
    ///
    /// Queues are persisted across processes, so after loading one the
    /// process-local counter may be behind the ids already in the file. Call
    /// this with the highest loaded id before allocating new ones.
    pub fn observe(value: u64) {
        NEXT_JOB_ID.fetch_max(value.saturating_add(1), Ordering::Relaxed);
    }

    /// Wraps a raw value (useful when loading persisted queues).
    pub const fn from_raw(value: u64) -> Self {
        Self(value)
    }

    /// The raw value.
    pub const fn value(self) -> u64 {
        self.0
    }
}

impl Default for JobId {
    fn default() -> Self {
        Self::next()
    }
}

impl fmt::Display for JobId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// The lifecycle state of a job.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    /// Waiting in the queue.
    #[default]
    Queued,
    /// Currently being transcoded.
    Running,
    /// Finished successfully.
    Completed,
    /// Finished with an error.
    Failed { message: String },
    /// Stopped by the user.
    Cancelled,
}

impl JobStatus {
    /// Whether no further transitions are expected without an explicit retry.
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Failed { .. } | Self::Cancelled
        )
    }

    /// Whether the job failed.
    pub fn is_failed(&self) -> bool {
        matches!(self, Self::Failed { .. })
    }

    /// A short label suitable for a status column.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Queued => "Queued",
            Self::Running => "Running",
            Self::Completed => "Completed",
            Self::Failed { .. } => "Failed",
            Self::Cancelled => "Cancelled",
        }
    }
}

impl fmt::Display for JobStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Failed { message } => write!(f, "Failed: {message}"),
            other => f.write_str(other.label()),
        }
    }
}

/// Output file metadata (upstream issue #104).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Metadata {
    /// The title tag, always emitted first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Every other tag, emitted in sorted order for determinism.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tags: BTreeMap<String, String>,
}

impl Metadata {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the title tag.
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Adds an arbitrary tag.
    pub fn with_tag(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.tags.insert(key.into(), value.into());
        self
    }

    /// Whether there is anything to emit.
    pub fn is_empty(&self) -> bool {
        self.title.is_none() && self.tags.is_empty()
    }
}

/// A complete transcode request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscodeJob {
    pub id: JobId,
    pub source: PathBuf,
    /// Additional input files, in playback order, for sources that span
    /// several files (a DVD/Blu-ray title). Empty means `source` alone.
    #[serde(default)]
    pub source_files: Vec<PathBuf>,
    pub destination: PathBuf,
    pub media: MediaInfo,
    pub video: VideoConfig,
    #[serde(default)]
    pub audio: Vec<AudioConfig>,
    #[serde(default)]
    pub subtitles: SubtitleConfig,
    #[serde(default)]
    pub trim: Trim,
    #[serde(default)]
    pub metadata: Metadata,
}

impl TranscodeJob {
    /// Builds a job with sensible defaults for the given media.
    pub fn new(
        source: impl Into<PathBuf>,
        destination: impl Into<PathBuf>,
        media: MediaInfo,
    ) -> Self {
        Self {
            id: JobId::next(),
            source: source.into(),
            source_files: Vec::new(),
            destination: destination.into(),
            media,
            video: VideoConfig::default(),
            audio: Vec::new(),
            subtitles: SubtitleConfig::default(),
            trim: Trim::default(),
            metadata: Metadata::default(),
        }
    }

    /// Sets the ordered files of a multi-file source (e.g. a disc title).
    ///
    /// With more than one file, ffmpeg receives them through the `concat:`
    /// protocol, which is why the files must share a format/codec (as DVD
    /// `VOB` or Blu-ray `M2TS` segments of one title do).
    pub fn with_source_files(mut self, files: impl IntoIterator<Item = PathBuf>) -> Self {
        self.source_files = files.into_iter().collect();
        self
    }

    /// The input target passed to ffmpeg.
    ///
    /// This is the source path, or a `concat:` URL when the title spans
    /// several files.
    pub fn input_target(&self) -> String {
        match self.source_files.as_slice() {
            [] => self.source.to_string_lossy().into_owned(),
            [single] => single.to_string_lossy().into_owned(),
            files => {
                let joined = files
                    .iter()
                    .map(|file| file.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("|");
                format!("concat:{joined}")
            }
        }
    }

    /// The output container, inferred from the destination extension
    /// (Matroska when the extension is unknown).
    pub fn container(&self) -> ContainerFormat {
        ContainerFormat::from_path(&self.destination).unwrap_or(ContainerFormat::Mkv)
    }

    /// The expected duration of the output after trimming.
    ///
    /// Used to turn ffmpeg's `time=` progress counter into a percentage.
    pub fn output_duration(&self) -> Duration {
        match (self.trim.start, self.trim.end) {
            (start, Some(end)) => end.saturating_sub(start.unwrap_or_default()),
            (Some(start), None) => self.media.duration.saturating_sub(start),
            (None, None) => self.media.duration,
        }
    }

    /// The video encoder this job will use.
    ///
    /// [`crate::config::HardwareAcceleration::Auto`] resolves to the software
    /// encoder here because argument generation has no access to the local
    /// ffmpeg build; the UI resolves it first with
    /// [`crate::hardware::EncoderSupport::select`].
    pub fn video_encoder(&self) -> HardwareEncoder {
        use crate::config::HardwareAcceleration;

        match self.video.hardware {
            HardwareAcceleration::None | HardwareAcceleration::Auto => {
                HardwareEncoder::software(self.video.codec)
            }
            HardwareAcceleration::Nvenc => match self.video.codec {
                VideoCodec::Avc => HardwareEncoder::H264Nvenc,
                VideoCodec::Hevc => HardwareEncoder::HevcNvenc,
            },
            HardwareAcceleration::Qsv => match self.video.codec {
                VideoCodec::Avc => HardwareEncoder::H264Qsv,
                VideoCodec::Hevc => HardwareEncoder::HevcQsv,
            },
            HardwareAcceleration::VideoToolbox => match self.video.codec {
                VideoCodec::Avc => HardwareEncoder::H264VideoToolbox,
                VideoCodec::Hevc => HardwareEncoder::HevcVideoToolbox,
            },
        }
    }

    /// Whether this job will tone map the video to SDR.
    ///
    /// * [`crate::config::ToneMap::None`] never tone maps.
    /// * [`crate::config::ToneMap::HdrToSdr`] tone maps HDR *and* wide gamut
    ///   content without HDR transfer metadata (upstream issue #101).
    /// * [`crate::config::ToneMap::Auto`] keeps HDR for HEVC output but tone
    ///   maps HDR into H.264, and always tone maps wide gamut content that has
    ///   no HDR transfer function.
    pub fn should_tone_map(&self) -> bool {
        use crate::config::ToneMap;

        let Some(stream) = self.media.primary_video() else {
            return false;
        };

        let hdr = stream.is_hdr();
        let wide_gamut_without_hdr = stream.is_wide_gamut_without_hdr();

        match self.video.tone_map {
            ToneMap::None => false,
            ToneMap::HdrToSdr => hdr || wide_gamut_without_hdr,
            ToneMap::Auto => wide_gamut_without_hdr || (hdr && self.video.codec == VideoCodec::Avc),
        }
    }

    /// The ffmpeg arguments for this job (the `ffmpeg` parameter is reserved
    /// for future encoder capability resolution and is intentionally unused).
    ///
    /// The returned vector never contains shell quoting: each element is one
    /// argv entry, ready for [`std::process::Command`].
    pub fn args(&self, _ffmpeg: &Path) -> Vec<String> {
        let mut args = Vec::new();
        let container = self.container();
        let tone_map = self.should_tone_map();
        let encoder = self.video_encoder();

        push_arg(&mut args, "-hide_banner", None::<&str>);
        push_arg(&mut args, "-y", None::<&str>);

        // Upstream issue #107: -ss before -i, -to for an end-only trim and
        // -t <duration> when both bounds are known.
        if let Some(start) = self.trim.start {
            args.push("-ss".into());
            args.push(format_timestamp(start));
        }

        if self.subtitles.mode == SubtitleMode::ForcedOnly {
            args.push("-forced_subs_only".into());
            args.push("1".into());
        }

        args.push("-i".into());
        args.push(self.input_target());

        match (self.trim.start, self.trim.end) {
            (None, Some(end)) => {
                args.push("-to".into());
                args.push(format_timestamp(end));
            }
            (Some(start), Some(end)) => {
                args.push("-t".into());
                args.push(format_timestamp(end.saturating_sub(start)));
            }
            _ => {}
        }

        if let Some(stream) = self.media.primary_video() {
            args.push("-map".into());
            args.push(format!("0:{}", stream.index));

            args.push("-c:v".into());
            args.push(encoder.name().into());

            self.push_preset(&mut args, encoder);
            self.push_rate_control(&mut args, encoder);
            self.push_color_args(&mut args, stream, tone_map, encoder);

            let filters = self.video_filters(stream, tone_map);
            if !filters.is_empty() {
                args.push("-vf".into());
                args.push(filters.join(","));
            }
        }

        self.push_audio_args(&mut args);
        self.push_subtitle_args(&mut args);
        self.push_metadata_args(&mut args);

        if self
            .audio
            .iter()
            .any(|audio| audio.codec == AudioCodec::TrueHd)
        {
            args.push("-max_muxing_queue_size".into());
            args.push("1024".into());
        }

        args.push("-f".into());
        args.push(container.muxer_name().into());

        if container == ContainerFormat::Mp4 {
            args.push("-movflags".into());
            if self.preserves_hdr_color(tone_map) {
                // Keep colour metadata in the MP4 so players see HDR.
                args.push("+faststart+write_colr".into());
            } else {
                args.push("+faststart".into());
            }
        }

        args.push(self.destination.to_string_lossy().into_owned());

        args
    }

    /// A [`Command`] that runs ffmpeg with this job's arguments.
    pub fn command(&self, ffmpeg: &Path) -> Command {
        let mut command = Command::new(ffmpeg);
        command.args(self.args(ffmpeg));
        command
    }

    /// Whether HDR colour metadata will be written to the output.
    fn preserves_hdr_color(&self, tone_map: bool) -> bool {
        !tone_map
            && self
                .media
                .primary_video()
                .is_some_and(VideoStreamInfo::is_hdr)
    }

    fn push_preset(&self, args: &mut Vec<String>, encoder: HardwareEncoder) {
        use crate::config::HardwareAcceleration;

        match encoder.acceleration() {
            // VideoToolbox has no x264-style preset option.
            HardwareAcceleration::VideoToolbox => {}
            HardwareAcceleration::Nvenc => {
                args.push("-preset".into());
                args.push(self.video.preset.nvenc_name().into());
            }
            _ => {
                args.push("-preset".into());
                args.push(self.video.preset.ffmpeg_name().into());
            }
        }
    }

    fn push_rate_control(&self, args: &mut Vec<String>, encoder: HardwareEncoder) {
        use crate::config::HardwareAcceleration;

        match self.video.rate_control {
            RateControl::Quality(quality) => match encoder.acceleration() {
                HardwareAcceleration::Nvenc => {
                    args.extend(["-rc".into(), "vbr".into()]);
                    args.extend(["-cq".into(), quality.to_string()]);
                    args.extend(["-b:v".into(), "0".into()]);
                }
                HardwareAcceleration::Qsv => {
                    args.extend(["-global_quality".into(), quality.to_string()]);
                }
                HardwareAcceleration::VideoToolbox => {
                    args.extend(["-q:v".into(), quality.to_string()]);
                }
                HardwareAcceleration::None | HardwareAcceleration::Auto => {
                    args.extend(["-crf".into(), quality.to_string()]);
                }
            },
            // Upstream issue #67: average bitrate with a maxrate cap and a
            // two-second buffer.
            RateControl::AverageBitrate(bitrate_kbps) => {
                let bitrate = format!("{bitrate_kbps}k");
                let buffer = format!("{}k", bitrate_kbps.saturating_mul(2));
                args.extend(["-b:v".into(), bitrate.clone()]);
                args.extend(["-maxrate".into(), bitrate]);
                args.extend(["-bufsize".into(), buffer]);
            }
        }
    }

    /// Upstream issue #70: colour tags are stream-level ffmpeg options, not
    /// x265-only parameters. x265 HDR10 parameters are added only for HEVC
    /// output of an HDR source.
    fn push_color_args(
        &self,
        args: &mut Vec<String>,
        stream: &VideoStreamInfo,
        tone_map: bool,
        encoder: HardwareEncoder,
    ) {
        if tone_map {
            // The tone map chain produces BT.709 SDR.
            for (flag, value) in [
                ("-color_primaries", "bt709"),
                ("-color_trc", "bt709"),
                ("-colorspace", "bt709"),
                ("-color_range", "tv"),
            ] {
                args.extend([flag.into(), value.into()]);
            }
            return;
        }

        if !stream.is_hdr() {
            return;
        }

        let primaries = stream
            .color
            .primaries
            .clone()
            .unwrap_or_else(|| "bt2020".into());
        let space = stream
            .color
            .space
            .clone()
            .unwrap_or_else(|| "bt2020nc".into());

        args.extend(["-color_primaries".into(), primaries]);
        args.extend(["-color_trc".into(), hdr_transfer(stream).into()]);
        args.extend(["-colorspace".into(), space]);
        args.extend([
            "-color_range".into(),
            color_range_value(stream.color.range.as_deref()).into(),
        ]);

        if (self.video.codec == VideoCodec::Hevc) && (encoder == HardwareEncoder::LibX265) {
            let transfer = hdr_transfer(stream);
            let params = format!("colorprim=bt2020:colormatrix=bt2020nc:transfer={transfer}");
            args.extend(["-x265-params".into(), params]);
        }
    }

    /// The deterministic video filter chain:
    /// burn-in subtitles, crop, scale, setsar, denoise, tone map.
    fn video_filters(&self, stream: &VideoStreamInfo, tone_map: bool) -> Vec<String> {
        let mut filters = Vec::new();
        let mut geometry_changed = false;

        if let Some(stream_index) = self.subtitles.burn_in {
            let relative = self
                .media
                .subtitles
                .iter()
                .position(|subtitle| subtitle.index == stream_index)
                .unwrap_or(0);
            filters.push(format!(
                "subtitles={}:si={relative}",
                escape_filter_path(&self.source)
            ));
        }

        match self.video.crop {
            CropConfig::Auto => {
                // Automatic detection needs a separate cropdetect pass; the
                // main encode intentionally emits no crop filter.
            }
            CropConfig::None => {}
            CropConfig::Manual {
                top,
                right,
                bottom,
                left,
            } => {
                let width = stream.storage_width.saturating_sub(left + right).max(2);
                let height = stream.storage_height.saturating_sub(top + bottom).max(2);
                filters.push(format!("crop={width}:{height}:{left}:{top}"));
                geometry_changed = true;
            }
            CropConfig::AspectRatio(aspect_ratio) => {
                if let Some(crop) = aspect_crop(stream, aspect_ratio) {
                    filters.push(crop);
                    geometry_changed = true;
                }
            }
            CropConfig::Detected(parameters) => {
                filters
                    .push(parameters.to_crop_filter(stream.storage_width, stream.storage_height));
                geometry_changed = true;
            }
        }

        if let Some(resolution) = self.video.resolution {
            filters.push(format!("scale={}:{}", resolution.width, resolution.height));
            geometry_changed = true;
        }

        if geometry_changed {
            filters.push("setsar=1:1".into());
        }

        if self.video.denoise {
            filters.push("hqdn3d=4:3:6:4.5".into());
        }

        if tone_map {
            filters.extend(TONEMAP_FILTERS.iter().map(|filter| (*filter).to_string()));
        }

        filters
    }

    fn push_audio_args(&self, args: &mut Vec<String>) {
        for (position, audio) in self.audio.iter().enumerate() {
            args.push("-map".into());
            args.push(format!("0:{}", audio.track_index));

            args.push(format!("-c:a:{position}"));
            args.push(audio.codec.encoder_name().into());

            if audio.codec == AudioCodec::Copy {
                continue;
            }

            args.push(format!("-ac:a:{position}"));
            args.push(audio.mixdown.channel_count().to_string());

            if audio.codec.supports_bitrate()
                && let Some(bitrate) = audio.quality.bitrate_kbps()
            {
                args.push(format!("-b:a:{position}"));
                args.push(format!("{bitrate}k"));
            }
        }
    }

    fn push_subtitle_args(&self, args: &mut Vec<String>) {
        // Burned-in subtitles become part of the video stream.
        if self.subtitles.burn_in.is_some() {
            return;
        }

        if self.subtitles.mode == SubtitleMode::None {
            return;
        }

        let codec = self.container().subtitle_codec();

        for (position, stream) in self.media.subtitles.iter().enumerate() {
            args.push("-map".into());
            args.push(format!("0:{}", stream.index));
            args.push(format!("-c:s:{position}"));
            args.push(codec.into());
        }
    }

    fn push_metadata_args(&self, args: &mut Vec<String>) {
        // Upstream issue #104: title first, then sorted tags.
        if let Some(title) = &self.metadata.title {
            args.push("-metadata".into());
            args.push(format!("title={title}"));
        }

        for (key, value) in &self.metadata.tags {
            if key.eq_ignore_ascii_case("title") {
                continue;
            }
            args.push("-metadata".into());
            args.push(format!("{key}={value}"));
        }
    }
}

/// The zscale/tonemap chain used to convert HDR or wide gamut to BT.709 SDR.
const TONEMAP_FILTERS: &[&str] = &[
    "zscale=t=linear:npl=100",
    "format=gbrpf32le",
    "zscale=p=bt709",
    "tonemap=hable:desat=0",
    "zscale=t=bt709:m=bt709:r=tv",
    "format=yuv420p",
];

fn push_arg(args: &mut Vec<String>, flag: &str, value: Option<&str>) {
    args.push(flag.to_string());
    if let Some(value) = value {
        args.push(value.to_string());
    }
}

/// Formats a duration as `HH:MM:SS.mmm` for ffmpeg's `-ss`/`-to`/`-t`.
pub fn format_timestamp(duration: Duration) -> String {
    let total_seconds = duration.as_secs();
    let millis = duration.subsec_millis();
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        total_seconds / 3600,
        (total_seconds % 3600) / 60,
        total_seconds % 60,
        millis
    )
}

/// The HDR transfer ffmpeg should tag the output with.
fn hdr_transfer(stream: &VideoStreamInfo) -> &'static str {
    if let Some(transfer) = &stream.color.transfer {
        let normalized = transfer
            .trim()
            .to_ascii_lowercase()
            .replace(['.', '-', '_'], "");
        match normalized.as_str() {
            "aribstdb67" | "hlg" => return "arib-std-b67",
            "smpte2084" | "pq" => return "smpte2084",
            _ => {}
        }
    }

    match stream.dynamic_range {
        DynamicRange::Hlg => "arib-std-b67",
        _ => "smpte2084",
    }
}

fn color_range_value(range: Option<&str>) -> &'static str {
    match range.map(str::to_ascii_lowercase).as_deref() {
        Some("pc" | "full" | "jpeg") => "pc",
        _ => "tv",
    }
}

/// Escapes a path for use inside an ffmpeg filter graph.
fn escape_filter_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .replace(':', "\\:")
        .replace('\'', "\\'")
        .replace(',', "\\,")
}

/// Center crop to a display aspect ratio, rounded to even dimensions.
fn aspect_crop(stream: &VideoStreamInfo, aspect_ratio: f64) -> Option<String> {
    if stream.storage_width < 2
        || stream.storage_height < 2
        || !aspect_ratio.is_finite()
        || aspect_ratio <= 0.0
    {
        return None;
    }

    let source_ratio = stream.storage_width as f64 / stream.storage_height as f64;

    if (source_ratio - aspect_ratio).abs() < 0.005 {
        return None;
    }

    if source_ratio > aspect_ratio {
        // The source is wider than the target: crop the sides.
        let width = ((stream.storage_height as f64 * aspect_ratio) as u32).max(2) & !1;
        let height = stream.storage_height & !1;
        let x = ((stream.storage_width.saturating_sub(width)) / 2) & !1;
        Some(format!("crop={width}:{height}:{x}:0"))
    } else {
        // The source is taller than the target: crop top and bottom.
        let height = ((stream.storage_width as f64 / aspect_ratio) as u32).max(2) & !1;
        let width = stream.storage_width & !1;
        let y = ((stream.storage_height.saturating_sub(height)) / 2) & !1;
        Some(format!("crop={width}:{height}:0:{y}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{
        AudioMixdown, AudioQuality, EncoderPreset, HardwareAcceleration, Resolution, ToneMap,
    };
    use crate::media::{AudioStreamInfo, ColorInfo, SubtitleStreamInfo};

    fn hdr_media() -> MediaInfo {
        MediaInfo {
            path: PathBuf::from("C:\\media\\input.mkv"),
            duration: Duration::from_secs(600),
            format_name: "matroska,webm".into(),
            size_bytes: 1_000,
            video: vec![VideoStreamInfo {
                index: 0,
                codec: "hevc".into(),
                width: 3840,
                height: 2160,
                storage_width: 3840,
                storage_height: 2160,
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
            subtitles: vec![
                SubtitleStreamInfo {
                    index: 2,
                    codec: "hdmv_pgs_subtitle".into(),
                    language: Some("eng".into()),
                    forced: false,
                    text_based: false,
                },
                SubtitleStreamInfo {
                    index: 3,
                    codec: "subrip".into(),
                    language: Some("eng".into()),
                    forced: true,
                    text_based: true,
                },
            ],
        }
    }

    fn sdr_media() -> MediaInfo {
        let mut media = hdr_media();
        media.video[0] = VideoStreamInfo {
            index: 0,
            codec: "h264".into(),
            width: 1920,
            height: 1080,
            storage_width: 1920,
            storage_height: 1080,
            frame_rate: 23.976,
            bit_depth: 8,
            pixel_format: Some("yuv420p".into()),
            dynamic_range: DynamicRange::Sdr,
            color: ColorInfo {
                primaries: Some("bt709".into()),
                transfer: Some("bt709".into()),
                space: Some("bt709".into()),
                range: Some("tv".into()),
            },
        };
        media
    }

    fn job(media: MediaInfo) -> TranscodeJob {
        TranscodeJob::new("C:\\media\\input.mkv", "C:\\media\\output.mkv", media)
    }

    /// Index of the first `flag` in the argument vector.
    fn position(args: &[String], flag: &str) -> usize {
        args.iter()
            .position(|arg| arg == flag)
            .unwrap_or_else(|| panic!("{flag} not found in {args:?}"))
    }

    /// The value following `flag`.
    fn value_of<'a>(args: &'a [String], flag: &str) -> &'a str {
        &args[position(args, flag) + 1]
    }

    fn assert_sequence(args: &[String], sequence: &[&str]) {
        let sequence: Vec<String> = sequence.iter().map(|item| item.to_string()).collect();
        assert!(
            args.windows(sequence.len())
                .any(|window| window == sequence),
            "expected {sequence:?} in {args:?}"
        );
    }

    #[test]
    fn formats_timestamps() {
        assert_eq!(format_timestamp(Duration::ZERO), "00:00:00.000");
        assert_eq!(
            format_timestamp(Duration::from_millis(65_500)),
            "00:01:05.500"
        );
        assert_eq!(
            format_timestamp(Duration::from_secs(3_725) + Duration::from_millis(1)),
            "01:02:05.001"
        );
    }

    #[test]
    fn job_ids_are_unique_and_displayable() {
        let a = JobId::next();
        let b = JobId::next();
        assert_ne!(a, b);
        assert!(b.value() > a.value());
        assert_eq!(JobId::from_raw(7).to_string(), "7");
        assert_eq!(JobId::from_raw(7).value(), 7);
    }

    #[test]
    fn status_helpers() {
        assert!(JobStatus::default().eq(&JobStatus::Queued));
        assert!(!JobStatus::Queued.is_terminal());
        assert!(!JobStatus::Running.is_terminal());
        assert!(JobStatus::Completed.is_terminal());
        assert!(JobStatus::Cancelled.is_terminal());

        let failed = JobStatus::Failed {
            message: "boom".into(),
        };
        assert!(failed.is_terminal());
        assert!(failed.is_failed());
        assert_eq!(failed.to_string(), "Failed: boom");
        assert_eq!(JobStatus::Running.to_string(), "Running");
    }

    #[test]
    fn metadata_entries() {
        let metadata = Metadata::new()
            .with_title("My Movie")
            .with_tag("artist", "Someone");
        assert!(!metadata.is_empty());
        assert_eq!(metadata.title.as_deref(), Some("My Movie"));
        assert_eq!(metadata.tags.get("artist").unwrap(), "Someone");
        assert!(Metadata::new().is_empty());
    }

    #[test]
    fn builds_basic_args_for_mkv() {
        let mut job = job(sdr_media());
        job.audio = vec![AudioConfig::copy(1)];
        let args = job.args(Path::new("ffmpeg"));

        assert_eq!(args[0], "-hide_banner");
        assert_eq!(args[1], "-y");
        assert_sequence(&args, &["-i", "C:\\media\\input.mkv"]);
        assert_sequence(&args, &["-map", "0:0"]);
        assert_sequence(&args, &["-c:v", "libx264"]);
        assert_sequence(&args, &["-preset", "medium"]);
        assert_sequence(&args, &["-crf", "23"]);
        assert_sequence(&args, &["-map", "0:1", "-c:a:0", "copy"]);
        assert_sequence(&args, &["-f", "matroska"]);
        assert_eq!(args.last().unwrap(), "C:\\media\\output.mkv");
        assert!(!args.iter().any(|arg| arg == "-movflags"));
    }

    #[test]
    fn mp4_gets_faststart() {
        let mut job = job(sdr_media());
        job.destination = "C:\\media\\output.mp4".into();
        let args = job.args(Path::new("ffmpeg"));

        assert_sequence(&args, &["-f", "mp4"]);
        assert_sequence(&args, &["-movflags", "+faststart"]);
    }

    #[test]
    fn hdr_mp4_gets_write_colr() {
        let mut job = job(hdr_media());
        job.destination = "C:\\media\\output.mp4".into();
        job.video.codec = VideoCodec::Hevc;
        job.video.tone_map = ToneMap::None;
        let args = job.args(Path::new("ffmpeg"));

        assert_sequence(&args, &["-movflags", "+faststart+write_colr"]);
    }

    #[test]
    fn hdr_hevc_emits_stream_level_color_tags_and_x265_params() {
        let mut job = job(hdr_media());
        job.video.codec = VideoCodec::Hevc;
        job.video.tone_map = ToneMap::None;
        let args = job.args(Path::new("ffmpeg"));

        assert!(!job.should_tone_map());
        assert_sequence(&args, &["-color_primaries", "bt2020"]);
        assert_sequence(&args, &["-color_trc", "smpte2084"]);
        assert_sequence(&args, &["-colorspace", "bt2020nc"]);
        assert_sequence(&args, &["-color_range", "tv"]);
        assert_sequence(&args, &["-c:v", "libx265"]);
        let params = value_of(&args, "-x265-params");
        assert!(params.contains("colorprim=bt2020"));
        assert!(params.contains("colormatrix=bt2020nc"));
        assert!(params.contains("transfer=smpte2084"));
    }

    #[test]
    fn hdr_avc_tone_maps_by_default() {
        let job = job(hdr_media());
        let args = job.args(Path::new("ffmpeg"));

        assert!(job.should_tone_map());
        assert_sequence(&args, &["-color_primaries", "bt709"]);
        assert_sequence(&args, &["-color_trc", "bt709"]);
        let filters = value_of(&args, "-vf");
        assert!(filters.contains("zscale=t=linear:npl=100"));
        assert!(filters.contains("tonemap=hable:desat=0"));
        assert!(filters.contains("format=yuv420p"));
        assert!(!args.iter().any(|arg| arg == "-x265-params"));
        // Tone mapped output is SDR, so no HDR colour box is written.
        assert!(!args.iter().any(|arg| arg.contains("write_colr")));
    }

    #[test]
    fn hdr_hevc_tone_maps_when_forced() {
        let mut job = job(hdr_media());
        job.video.codec = VideoCodec::Hevc;
        job.video.tone_map = ToneMap::HdrToSdr;
        let args = job.args(Path::new("ffmpeg"));

        assert!(job.should_tone_map());
        assert!(value_of(&args, "-vf").contains("tonemap="));
        assert!(!args.iter().any(|arg| arg == "-x265-params"));
    }

    #[test]
    fn wide_gamut_without_hdr_tone_maps_by_default() {
        let mut media = sdr_media();
        media.video[0].color.primaries = Some("bt2020".into());
        media.video[0].color.transfer = None;
        media.video[0].dynamic_range = DynamicRange::Unknown;
        let job = job(media);

        assert!(job.should_tone_map());
        let args = job.args(Path::new("ffmpeg"));
        assert!(value_of(&args, "-vf").contains("tonemap="));
    }

    #[test]
    fn wide_gamut_without_hdr_can_disable_tone_mapping() {
        let mut media = sdr_media();
        media.video[0].color.primaries = Some("bt2020".into());
        media.video[0].color.transfer = None;
        let mut job = job(media);
        job.video.tone_map = ToneMap::None;

        assert!(!job.should_tone_map());
        let args = job.args(Path::new("ffmpeg"));
        assert!(!args.iter().any(|arg| arg == "-vf"));
    }

    #[test]
    fn bitrate_limit_emits_b_v_maxrate_and_bufsize() {
        let mut job = job(sdr_media());
        job.video.rate_control = RateControl::AverageBitrate(5_000);
        let args = job.args(Path::new("ffmpeg"));

        assert_sequence(&args, &["-b:v", "5000k"]);
        assert_sequence(&args, &["-maxrate", "5000k"]);
        assert_sequence(&args, &["-bufsize", "10000k"]);
        assert!(!args.iter().any(|arg| arg == "-crf"));
    }

    #[test]
    fn bitrate_limit_works_for_hardware_encoders_too() {
        let mut job = job(sdr_media());
        job.video.hardware = HardwareAcceleration::Nvenc;
        job.video.rate_control = RateControl::AverageBitrate(2_500);
        let args = job.args(Path::new("ffmpeg"));

        assert_sequence(&args, &["-c:v", "h264_nvenc"]);
        assert_sequence(&args, &["-b:v", "2500k"]);
        assert_sequence(&args, &["-maxrate", "2500k"]);
        assert_sequence(&args, &["-bufsize", "5000k"]);
    }

    #[test]
    fn quality_maps_per_encoder_family() {
        let mut job = job(sdr_media());
        job.video.rate_control = RateControl::Quality(20);
        assert_sequence(&job.args(Path::new("ffmpeg")), &["-crf", "20"]);

        job.video.hardware = HardwareAcceleration::Nvenc;
        assert_sequence(&job.args(Path::new("ffmpeg")), &["-cq", "20"]);

        job.video.hardware = HardwareAcceleration::Qsv;
        assert_sequence(&job.args(Path::new("ffmpeg")), &["-global_quality", "20"]);

        job.video.hardware = HardwareAcceleration::VideoToolbox;
        assert_sequence(&job.args(Path::new("ffmpeg")), &["-q:v", "20"]);
    }

    #[test]
    fn preset_maps_per_encoder_family() {
        let mut job = job(sdr_media());
        job.video.preset = EncoderPreset::Slow;
        assert_sequence(&job.args(Path::new("ffmpeg")), &["-preset", "slow"]);

        job.video.hardware = HardwareAcceleration::Nvenc;
        assert_sequence(&job.args(Path::new("ffmpeg")), &["-preset", "p6"]);

        job.video.hardware = HardwareAcceleration::VideoToolbox;
        assert!(
            !job.args(Path::new("ffmpeg"))
                .iter()
                .any(|arg| arg == "-preset")
        );
    }

    #[test]
    fn selects_hardware_encoder_names() {
        let mut job = job(sdr_media());
        job.video.hardware = HardwareAcceleration::Nvenc;
        assert_sequence(&job.args(Path::new("ffmpeg")), &["-c:v", "h264_nvenc"]);

        job.video.hardware = HardwareAcceleration::Qsv;
        job.video.codec = VideoCodec::Hevc;
        assert_sequence(&job.args(Path::new("ffmpeg")), &["-c:v", "hevc_qsv"]);

        job.video.hardware = HardwareAcceleration::VideoToolbox;
        assert_sequence(
            &job.args(Path::new("ffmpeg")),
            &["-c:v", "hevc_videotoolbox"],
        );

        // Auto falls back to software without detection information.
        job.video.hardware = HardwareAcceleration::Auto;
        assert_sequence(&job.args(Path::new("ffmpeg")), &["-c:v", "libx265"]);
    }

    #[test]
    fn start_only_is_ss_before_input() {
        let mut job = job(sdr_media());
        job.trim.start = Some(Duration::from_secs(10));
        let args = job.args(Path::new("ffmpeg"));

        let ss = position(&args, "-ss");
        let input = position(&args, "-i");
        assert!(ss < input);
        assert_eq!(args[ss + 1], "00:00:10.000");
        assert!(!args.iter().any(|arg| arg == "-to" || arg == "-t"));
    }

    #[test]
    fn end_only_is_to_after_input() {
        let mut job = job(sdr_media());
        job.trim.end = Some(Duration::from_secs(90));
        let args = job.args(Path::new("ffmpeg"));

        let input = position(&args, "-i");
        let to = position(&args, "-to");
        assert!(to > input);
        assert_eq!(args[to + 1], "00:01:30.000");
        assert!(!args.iter().any(|arg| arg == "-ss" || arg == "-t"));
    }

    #[test]
    fn multi_file_source_uses_the_concat_protocol() {
        let mut job = job(sdr_media());
        job.source = PathBuf::from(r"C:\disc\VIDEO_TS\VTS_01_1.VOB");
        job = job.with_source_files(vec![
            PathBuf::from(r"C:\disc\VIDEO_TS\VTS_01_1.VOB"),
            PathBuf::from(r"C:\disc\VIDEO_TS\VTS_01_2.VOB"),
        ]);

        let args = job.args(Path::new("ffmpeg"));
        let input = position(&args, "-i");
        assert_eq!(
            args[input + 1],
            r"concat:C:\disc\VIDEO_TS\VTS_01_1.VOB|C:\disc\VIDEO_TS\VTS_01_2.VOB"
        );
    }

    #[test]
    fn single_file_source_does_not_use_the_concat_protocol() {
        let job = job(sdr_media()).with_source_files(vec![PathBuf::from("input.mkv")]);
        assert_eq!(job.input_target(), "input.mkv");
    }

    #[test]
    fn source_files_default_to_empty_when_missing_from_json() {
        let job = job(sdr_media());
        let mut value = serde_json::to_value(&job).unwrap();
        value.as_object_mut().unwrap().remove("source_files");

        let parsed: TranscodeJob = serde_json::from_value(value).unwrap();
        assert!(parsed.source_files.is_empty());
        assert_eq!(parsed.input_target(), job.source.to_string_lossy());
    }

    #[test]
    fn start_and_end_use_duration_after_input() {
        let mut job = job(sdr_media());
        job.trim.start = Some(Duration::from_secs(10));
        job.trim.end = Some(Duration::from_secs(40));
        let args = job.args(Path::new("ffmpeg"));

        let ss = position(&args, "-ss");
        let input = position(&args, "-i");
        let t = position(&args, "-t");
        assert!(ss < input);
        assert!(t > input);
        assert_eq!(args[t + 1], "00:00:30.000");
        assert!(!args.iter().any(|arg| arg == "-to"));
    }

    #[test]
    fn inverted_trim_clamps_to_zero() {
        let mut job = job(sdr_media());
        job.trim.start = Some(Duration::from_secs(40));
        job.trim.end = Some(Duration::from_secs(10));
        let args = job.args(Path::new("ffmpeg"));
        assert_eq!(value_of(&args, "-t"), "00:00:00.000");
    }

    #[test]
    fn metadata_title_is_emitted_first() {
        let mut job = job(sdr_media());
        job.metadata = Metadata::new()
            .with_tag("artist", "Someone")
            .with_tag("comment", "hello")
            .with_title("The Title");

        let args = job.args(Path::new("ffmpeg"));
        let metadata: Vec<&String> = args
            .iter()
            .enumerate()
            .filter(|(index, _)| *index > 0 && args[index - 1] == "-metadata")
            .map(|(_, value)| value)
            .collect();

        assert_eq!(
            metadata,
            vec![
                &"title=The Title".to_string(),
                &"artist=Someone".to_string(),
                &"comment=hello".to_string()
            ]
        );
    }

    #[test]
    fn title_tag_is_not_emitted_twice() {
        let mut job = job(sdr_media());
        job.metadata = Metadata::new().with_title("A").with_tag("title", "B");
        let args = job.args(Path::new("ffmpeg"));
        let count = args
            .windows(2)
            .filter(|window| window[0] == "-metadata" && window[1].starts_with("title="))
            .count();
        assert_eq!(count, 1);
        assert_sequence(&args, &["-metadata", "title=A"]);
    }

    #[test]
    fn audio_copy_has_no_mixdown_or_bitrate() {
        let mut job = job(sdr_media());
        job.audio = vec![AudioConfig::copy(1)];
        let args = job.args(Path::new("ffmpeg"));

        assert_sequence(&args, &["-map", "0:1", "-c:a:0", "copy"]);
        assert!(!args.iter().any(|arg| arg.starts_with("-ac:")));
        assert!(!args.iter().any(|arg| arg.starts_with("-b:a:")));
    }

    #[test]
    fn audio_transcode_sets_mixdown_and_bitrate() {
        let mut job = job(sdr_media());
        job.audio = vec![AudioConfig {
            track_index: 1,
            codec: AudioCodec::Aac,
            mixdown: AudioMixdown::Surround51,
            quality: AudioQuality::High,
        }];
        let args = job.args(Path::new("ffmpeg"));

        assert_sequence(&args, &["-c:a:0", "aac"]);
        assert_sequence(&args, &["-ac:a:0", "6"]);
        assert_sequence(&args, &["-b:a:0", "320k"]);
    }

    #[test]
    fn multiple_audio_tracks_are_numbered() {
        let mut job = job(sdr_media());
        job.audio = vec![AudioConfig::copy(1), AudioConfig::new(1, AudioCodec::Ac3)];
        let args = job.args(Path::new("ffmpeg"));

        assert_sequence(&args, &["-c:a:0", "copy"]);
        assert_sequence(&args, &["-c:a:1", "ac3"]);
    }

    #[test]
    fn truehd_audio_sets_muxing_queue() {
        let mut job = job(sdr_media());
        job.audio = vec![AudioConfig::new(1, AudioCodec::TrueHd)];
        let args = job.args(Path::new("ffmpeg"));

        assert_sequence(&args, &["-max_muxing_queue_size", "1024"]);
    }

    #[test]
    fn no_audio_configs_means_no_audio_mapping() {
        let job = job(sdr_media());
        let args = job.args(Path::new("ffmpeg"));
        assert!(!args.iter().any(|arg| arg == "0:1"));
    }

    #[test]
    fn subtitles_all_copies_for_mkv() {
        let mut job = job(sdr_media());
        job.subtitles = SubtitleConfig::new(SubtitleMode::All);
        let args = job.args(Path::new("ffmpeg"));

        assert_sequence(&args, &["-map", "0:2", "-c:s:0", "copy"]);
        assert_sequence(&args, &["-map", "0:3", "-c:s:1", "copy"]);
        assert!(!args.iter().any(|arg| arg == "-forced_subs_only"));
    }

    #[test]
    fn subtitles_all_converts_to_mov_text_for_mp4() {
        let mut job = job(sdr_media());
        job.destination = "out.mp4".into();
        job.subtitles = SubtitleConfig::new(SubtitleMode::All);
        let args = job.args(Path::new("ffmpeg"));

        assert_sequence(&args, &["-map", "0:2", "-c:s:0", "mov_text"]);
        assert_sequence(&args, &["-map", "0:3", "-c:s:1", "mov_text"]);
    }

    #[test]
    fn subtitles_forced_only_adds_flag() {
        let mut job = job(sdr_media());
        job.subtitles = SubtitleConfig::new(SubtitleMode::ForcedOnly);
        let args = job.args(Path::new("ffmpeg"));

        let flag = position(&args, "-forced_subs_only");
        let input = position(&args, "-i");
        assert!(flag < input);
        assert_eq!(args[flag + 1], "1");
        assert_sequence(&args, &["-c:s:0", "copy"]);
    }

    #[test]
    fn subtitles_none_maps_nothing() {
        let job = job(sdr_media());
        let args = job.args(Path::new("ffmpeg"));
        assert!(!args.iter().any(|arg| arg.starts_with("-c:s")));
        assert!(
            !args
                .windows(2)
                .any(|window| window[0] == "-map" && (window[1] == "0:2" || window[1] == "0:3"))
        );
    }

    #[test]
    fn subtitle_burn_in_uses_subtitles_filter() {
        let mut job = job(sdr_media());
        job.source = "C:\\media\\input.mkv".into();
        job.subtitles = SubtitleConfig::burn(3);
        let args = job.args(Path::new("ffmpeg"));

        // Stream 3 is the second subtitle stream.
        let filter = value_of(&args, "-vf");
        assert!(filter.contains("subtitles="));
        assert!(filter.contains("si=1"));
        assert!(filter.contains("C\\:/media/input.mkv"));
        assert!(!args.iter().any(|arg| arg.starts_with("-c:s")));
        assert!(
            !args
                .windows(2)
                .any(|window| window[0] == "-map" && window[1] == "0:3")
        );
    }

    #[test]
    fn manual_crop_filter() {
        let mut job = job(sdr_media());
        job.video.crop = CropConfig::Manual {
            top: 10,
            right: 20,
            bottom: 30,
            left: 40,
        };
        let args = job.args(Path::new("ffmpeg"));
        let filter = value_of(&args, "-vf");

        // 1920 - 40 - 20 = 1860, 1080 - 10 - 30 = 1040
        assert_eq!(filter, "crop=1860:1040:40:10,setsar=1:1");
    }

    #[test]
    fn aspect_ratio_crop() {
        let mut job = job(sdr_media());
        job.video.crop = CropConfig::AspectRatio(2.39);
        let args = job.args(Path::new("ffmpeg"));
        let filter = value_of(&args, "-vf");

        // 1080 * 2.39 = 2581 > 1920, so crop the height instead:
        // 1920 / 2.39 = 803 -> 802 (even), centered: (1080 - 802) / 2 = 138 -> 138.
        assert_eq!(filter, "crop=1920:802:0:138,setsar=1:1");
    }

    #[test]
    fn aspect_ratio_matching_source_emits_no_crop() {
        let mut job = job(sdr_media());
        job.video.crop = CropConfig::AspectRatio(16.0 / 9.0);
        let args = job.args(Path::new("ffmpeg"));
        assert!(!args.iter().any(|arg| arg == "-vf"));
    }

    #[test]
    fn auto_crop_emits_no_filter() {
        let mut job = job(sdr_media());
        job.video.crop = CropConfig::Auto;
        assert!(job.video.crop.is_auto());
        assert!(!job.video.crop.produces_filter());
        let args = job.args(Path::new("ffmpeg"));
        assert!(!args.iter().any(|arg| arg == "-vf"));
    }

    #[test]
    fn detected_crop_emits_the_crop_filter() {
        let mut job = job(sdr_media());
        job.video.crop = CropConfig::Detected(crate::media::CropParameters {
            top: 140,
            right: 0,
            bottom: 140,
            left: 0,
        });
        assert!(job.video.crop.produces_filter());

        let args = job.args(Path::new("ffmpeg"));
        assert_eq!(value_of(&args, "-vf"), "crop=1920:800:0:140,setsar=1:1");
    }

    #[test]
    fn output_duration_accounts_for_trimming() {
        let mut job = job(sdr_media()); // 600 seconds
        assert_eq!(job.output_duration(), Duration::from_secs(600));

        job.trim.start = Some(Duration::from_secs(100));
        assert_eq!(job.output_duration(), Duration::from_secs(500));

        job.trim.end = Some(Duration::from_secs(250));
        assert_eq!(job.output_duration(), Duration::from_secs(150));

        job.trim.start = None;
        assert_eq!(job.output_duration(), Duration::from_secs(250));

        job.trim.end = Some(Duration::from_secs(5));
        job.trim.start = Some(Duration::from_secs(10));
        assert_eq!(job.output_duration(), Duration::ZERO);
    }

    #[test]
    fn filters_combine_in_deterministic_order() {
        let mut job = job(hdr_media());
        job.video.crop = CropConfig::Manual {
            top: 0,
            right: 0,
            bottom: 0,
            left: 0,
        };
        job.video.resolution = Some(Resolution::new(1280, 720));
        job.video.denoise = true;
        let filter = value_of(&job.args(Path::new("ffmpeg")), "-vf").to_string();

        let crop = filter.find("crop=").unwrap();
        let scale = filter.find("scale=").unwrap();
        let setsar = filter.find("setsar=").unwrap();
        let denoise = filter.find("hqdn3d=").unwrap();
        let tonemap = filter.find("tonemap=").unwrap();

        assert!(crop < scale);
        assert!(scale < setsar);
        assert!(setsar < denoise);
        assert!(denoise < tonemap);
    }

    #[test]
    fn no_filters_when_nothing_requested() {
        let job = job(sdr_media());
        let args = job.args(Path::new("ffmpeg"));
        assert!(!args.iter().any(|arg| arg == "-vf"));
    }

    #[test]
    fn hlg_source_tags_hlg_transfer() {
        let mut media = hdr_media();
        media.video[0].dynamic_range = DynamicRange::Hlg;
        media.video[0].color.transfer = Some("arib-std-b67".into());
        let mut job = job(media);
        job.video.codec = VideoCodec::Hevc;
        job.video.tone_map = ToneMap::None;
        let args = job.args(Path::new("ffmpeg"));

        assert_sequence(&args, &["-color_trc", "arib-std-b67"]);
        assert!(value_of(&args, "-x265-params").contains("transfer=arib-std-b67"));
    }

    #[test]
    fn full_range_source_is_preserved() {
        let mut media = hdr_media();
        media.video[0].color.range = Some("pc".into());
        let mut job = job(media);
        job.video.codec = VideoCodec::Hevc;
        job.video.tone_map = ToneMap::None;
        let args = job.args(Path::new("ffmpeg"));
        assert_sequence(&args, &["-color_range", "pc"]);
    }

    #[test]
    fn audio_only_media_skips_video_args() {
        let mut media = sdr_media();
        media.video.clear();
        let mut job = job(media);
        job.audio = vec![AudioConfig::copy(1)];
        let args = job.args(Path::new("ffmpeg"));

        assert!(!args.iter().any(|arg| arg == "-c:v"));
        assert_sequence(&args, &["-c:a:0", "copy"]);
    }

    #[test]
    fn command_uses_ffmpeg_path_and_args() {
        let job = job(sdr_media());
        let command = job.command(Path::new("C:\\tools\\ffmpeg.exe"));
        let program = command.get_program().to_string_lossy().into_owned();
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();

        assert_eq!(program, "C:\\tools\\ffmpeg.exe");
        assert_eq!(args, job.args(Path::new("C:\\tools\\ffmpeg.exe")));
    }

    #[test]
    fn args_are_deterministic() {
        let job = job(hdr_media());
        let first = job.args(Path::new("ffmpeg"));
        let second = job.args(Path::new("ffmpeg"));
        assert_eq!(first, second);
    }

    #[test]
    fn job_roundtrips_through_json() {
        let mut job = job(hdr_media());
        job.audio = vec![AudioConfig::copy(1)];
        job.trim = Trim::new(Some(Duration::from_secs(5)), Some(Duration::from_secs(50)));
        job.metadata = Metadata::new().with_title("Movie").with_tag("year", "2024");

        let json = serde_json::to_string(&job).unwrap();
        let parsed: TranscodeJob = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, job);
        assert_eq!(
            parsed.args(Path::new("ffmpeg")),
            job.args(Path::new("ffmpeg"))
        );
    }
}
