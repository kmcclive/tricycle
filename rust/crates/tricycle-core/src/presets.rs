//! Job templates and content-based preset recommendation (upstream issue
//! #117).

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::config::{
    AudioConfig, ContainerFormat, CropConfig, EncoderPreset, RateControl, Resolution,
    SubtitleConfig, ToneMap, VideoCodec, VideoConfig,
};
use crate::media::MediaInfo;

/// Conditions that decide whether a template fits a piece of media.
///
/// All conditions are optional; a template with no conditions matches
/// everything. `max_height` is exclusive, so resolution bands can be written
/// as `[720, 1080)`, `[1080, 2160)` and `[2160, ...)`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MatchConditions {
    pub min_height: Option<u32>,
    pub max_height: Option<u32>,
    pub hdr: Option<bool>,
    pub min_duration_secs: Option<u64>,
    pub max_duration_secs: Option<u64>,
}

impl MatchConditions {
    /// Whether `media` satisfies every condition.
    pub fn matches(&self, media: &MediaInfo) -> bool {
        let Some(video) = media.primary_video() else {
            return false;
        };

        if self.min_height.is_some_and(|min| video.height < min) {
            return false;
        }
        if self.max_height.is_some_and(|max| video.height >= max) {
            return false;
        }
        if self.hdr.is_some_and(|hdr| media.is_hdr() != hdr) {
            return false;
        }

        let seconds = media.duration.as_secs();
        if self.min_duration_secs.is_some_and(|min| seconds < min) {
            return false;
        }
        if self.max_duration_secs.is_some_and(|max| seconds > max) {
            return false;
        }

        true
    }

    /// How specific the conditions are. More constraints means a better
    /// match when several templates apply.
    pub fn score(&self) -> u32 {
        [
            self.min_height.is_some(),
            self.max_height.is_some(),
            self.hdr.is_some(),
            self.min_duration_secs.is_some(),
            self.max_duration_secs.is_some(),
        ]
        .iter()
        .filter(|set| **set)
        .count() as u32
    }
}

/// A reusable set of transcode settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct JobTemplate {
    /// Unique, stable identifier (also used as the `--template` name).
    pub name: String,
    /// Human readable description.
    pub description: String,
    pub container: ContainerFormat,
    pub video: VideoConfig,
    pub audio: Vec<AudioConfig>,
    pub subtitles: SubtitleConfig,
    /// When this template should be recommended.
    pub conditions: MatchConditions,
}

impl Default for JobTemplate {
    fn default() -> Self {
        Self {
            name: String::new(),
            description: String::new(),
            container: ContainerFormat::Mkv,
            video: VideoConfig::default(),
            audio: Vec::new(),
            subtitles: SubtitleConfig::default(),
            conditions: MatchConditions::default(),
        }
    }
}

impl JobTemplate {
    /// Whether this template applies to `media`.
    pub fn matches(&self, media: &MediaInfo) -> bool {
        self.conditions.matches(media)
    }

    /// How good a match this template is for `media` (0 when it does not
    /// apply).
    pub fn score(&self, media: &MediaInfo) -> u32 {
        if self.matches(media) {
            self.conditions.score()
        } else {
            0
        }
    }
}

/// The built-in template list, initialized once.
pub fn builtin() -> &'static [JobTemplate] {
    static BUILTINS: OnceLock<Vec<JobTemplate>> = OnceLock::new();
    BUILTINS.get_or_init(|| {
        vec![
            JobTemplate {
                name: "hdr-hevc".into(),
                description: "HDR sources: HEVC, preserve HDR metadata".into(),
                container: ContainerFormat::Mkv,
                video: VideoConfig {
                    codec: VideoCodec::Hevc,
                    rate_control: RateControl::Quality(20),
                    preset: EncoderPreset::Slow,
                    tone_map: ToneMap::None,
                    ..VideoConfig::default()
                },
                conditions: MatchConditions {
                    hdr: Some(true),
                    ..MatchConditions::default()
                },
                ..JobTemplate::default()
            },
            JobTemplate {
                name: "uhd-hevc".into(),
                description: "4K SDR: HEVC for size".into(),
                container: ContainerFormat::Mkv,
                video: VideoConfig {
                    codec: VideoCodec::Hevc,
                    rate_control: RateControl::Quality(22),
                    preset: EncoderPreset::Slow,
                    ..VideoConfig::default()
                },
                conditions: MatchConditions {
                    hdr: Some(false),
                    min_height: Some(2160),
                    ..MatchConditions::default()
                },
                ..JobTemplate::default()
            },
            JobTemplate {
                name: "hd-avc".into(),
                description: "720p-1080p SDR: H.264 for compatibility".into(),
                container: ContainerFormat::Mp4,
                video: VideoConfig {
                    codec: VideoCodec::Avc,
                    rate_control: RateControl::Quality(20),
                    ..VideoConfig::default()
                },
                conditions: MatchConditions {
                    hdr: Some(false),
                    min_height: Some(720),
                    max_height: Some(2160),
                    ..MatchConditions::default()
                },
                ..JobTemplate::default()
            },
            JobTemplate {
                name: "sd-avc".into(),
                description: "SD SDR: H.264, scaled to 720p".into(),
                container: ContainerFormat::Mp4,
                video: VideoConfig {
                    codec: VideoCodec::Avc,
                    rate_control: RateControl::Quality(22),
                    resolution: Some(Resolution::new(1280, 720)),
                    crop: CropConfig::None,
                    ..VideoConfig::default()
                },
                conditions: MatchConditions {
                    hdr: Some(false),
                    max_height: Some(720),
                    ..MatchConditions::default()
                },
                ..JobTemplate::default()
            },
        ]
    })
}

/// A copy of every built-in template.
pub fn builtin_templates() -> Vec<JobTemplate> {
    builtin().to_vec()
}

/// Looks a built-in template up by name.
pub fn find_builtin(name: &str) -> Option<&'static JobTemplate> {
    builtin().iter().find(|template| template.name == name)
}

/// Picks the built-in template that best matches `media`.
///
/// "Best" means the matching template with the most specific conditions; the
/// first template wins ties so the result is deterministic.
pub fn recommend_preset(media: &MediaInfo) -> Option<&str> {
    let mut best: Option<&'static JobTemplate> = None;

    for template in builtin() {
        if !template.matches(media) {
            continue;
        }
        match best {
            Some(current) if current.conditions.score() >= template.conditions.score() => {}
            _ => best = Some(template),
        }
    }

    best.map(|template| template.name.as_str())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use crate::media::{ColorInfo, DynamicRange, VideoStreamInfo};

    use super::*;

    fn media(height: u32, hdr: bool) -> MediaInfo {
        MediaInfo {
            path: PathBuf::from("input.mkv"),
            duration: Duration::from_secs(600),
            format_name: "matroska,webm".into(),
            size_bytes: 1,
            video: vec![VideoStreamInfo {
                index: 0,
                codec: "hevc".into(),
                width: height * 16 / 9,
                height,
                storage_width: height * 16 / 9,
                storage_height: height,
                frame_rate: 24.0,
                bit_depth: 10,
                pixel_format: Some("yuv420p10le".into()),
                dynamic_range: if hdr {
                    DynamicRange::Hdr10
                } else {
                    DynamicRange::Sdr
                },
                color: ColorInfo {
                    primaries: Some(if hdr { "bt2020" } else { "bt709" }.into()),
                    transfer: Some(if hdr { "smpte2084" } else { "bt709" }.into()),
                    ..ColorInfo::default()
                },
            }],
            ..MediaInfo::default()
        }
    }

    #[test]
    fn builtins_are_unique_and_named() {
        let templates = builtin_templates();
        assert!(templates.len() >= 4);

        let mut names: Vec<_> = templates
            .iter()
            .map(|template| template.name.clone())
            .collect();
        names.sort();
        let count = names.len();
        names.dedup();
        assert_eq!(names.len(), count, "duplicate template names");

        assert!(templates.iter().all(|template| !template.name.is_empty()));
        assert_eq!(builtin_templates(), builtin_templates());
    }

    #[test]
    fn recommends_by_resolution_and_hdr() {
        assert_eq!(recommend_preset(&media(2160, true)), Some("hdr-hevc"));
        assert_eq!(recommend_preset(&media(1080, true)), Some("hdr-hevc"));
        assert_eq!(recommend_preset(&media(2160, false)), Some("uhd-hevc"));
        assert_eq!(recommend_preset(&media(1080, false)), Some("hd-avc"));
        assert_eq!(recommend_preset(&media(720, false)), Some("hd-avc"));
        assert_eq!(recommend_preset(&media(480, false)), Some("sd-avc"));
    }

    #[test]
    fn recommends_nothing_without_video() {
        let mut media = media(1080, false);
        media.video.clear();
        assert_eq!(recommend_preset(&media), None);
    }

    #[test]
    fn conditions_match_ranges_and_durations() {
        let conditions = MatchConditions {
            min_height: Some(720),
            max_height: Some(2160),
            hdr: Some(false),
            min_duration_secs: Some(60),
            max_duration_secs: Some(3600),
        };

        assert!(conditions.matches(&media(1080, false)));
        assert!(!conditions.matches(&media(480, false)));
        assert!(!conditions.matches(&media(2160, false)));
        assert!(!conditions.matches(&media(1080, true)));

        let mut short = media(1080, false);
        short.duration = Duration::from_secs(10);
        assert!(!conditions.matches(&short));

        let mut long = media(1080, false);
        long.duration = Duration::from_secs(7_200);
        assert!(!conditions.matches(&long));
    }

    #[test]
    fn empty_conditions_match_any_video() {
        let conditions = MatchConditions::default();
        assert!(conditions.matches(&media(480, false)));
        assert!(conditions.matches(&media(2160, true)));
        assert!(!conditions.matches(&MediaInfo::default()));
        assert_eq!(conditions.score(), 0);
    }

    #[test]
    fn score_counts_constraints() {
        let conditions = MatchConditions {
            min_height: Some(1),
            hdr: Some(true),
            ..MatchConditions::default()
        };
        assert_eq!(conditions.score(), 2);
    }

    #[test]
    fn template_matches_and_scores() {
        let template = find_builtin("hd-avc").unwrap();
        assert!(template.matches(&media(1080, false)));
        assert_eq!(template.score(&media(1080, false)), 3);
        assert_eq!(template.score(&media(480, false)), 0);
        assert!(find_builtin("nope").is_none());
    }

    #[test]
    fn template_roundtrips_through_json() {
        let template = find_builtin("hdr-hevc").unwrap().clone();
        let json = serde_json::to_string(&template).unwrap();
        let parsed: JobTemplate = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, template);

        // Partial JSON falls back to defaults.
        let partial: JobTemplate = serde_json::from_str(r#"{"name":"custom"}"#).unwrap();
        assert_eq!(partial.name, "custom");
        assert_eq!(partial.container, ContainerFormat::Mkv);
    }
}
