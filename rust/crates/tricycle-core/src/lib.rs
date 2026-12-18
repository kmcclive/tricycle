//! Core domain library for the Rust rewrite of Tricycle.
//!
//! The crate deliberately contains no UI code so it can be exercised by unit
//! tests on every platform. Process execution is confined to
//! [`probe::inspect`] (ffprobe), [`crop::detect_crop`] (ffmpeg cropdetect) and
//! [`runner`] (ffmpeg transcoding). The CLI and the GPUI front-end are thin
//! shells around this crate.

pub mod config;
pub mod crop;
pub mod disc;
pub mod hardware;
pub mod i18n;
pub mod job;
pub mod media;
pub mod presets;
pub mod probe;
pub mod queue;
pub mod runner;
pub mod settings;
pub mod source;

pub use config::{
    AudioCodec, AudioConfig, AudioMixdown, AudioQuality, ContainerFormat, CropConfig,
    EncoderPreset, HardwareAcceleration, RateControl, Resolution, SubtitleConfig, SubtitleMode,
    ToneMap, Trim, VideoCodec, VideoConfig,
};
pub use crop::{DetectError, detect_crop, parse_cropdetect_output};
pub use disc::{Chapter, DiscTitle, enumerate_titles};
pub use hardware::{EncoderSupport, HardwareEncoder, detect_encoders};
pub use i18n::{Language, Translator};
pub use job::{JobId, JobStatus, Metadata, TranscodeJob, format_timestamp};
pub use media::{
    AudioStreamInfo, ColorInfo, CropParameters, DynamicRange, MediaInfo, MediaWarning,
    SubtitleStreamInfo, VideoStreamInfo,
};
pub use presets::{JobTemplate, builtin_templates, recommend_preset};
pub use probe::{ProbeError, inspect, parse_ffprobe_json};
pub use queue::{JobQueue, QueuedJob};
pub use runner::{
    RunError, RunOutcome, TranscodeProgress, parse_progress_line, run_job, run_with_progress,
};
pub use settings::{AppSettings, SavedConfig, SettingsError};
pub use source::{DiscKind, SourceError, SourceSpec};
