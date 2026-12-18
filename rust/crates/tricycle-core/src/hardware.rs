//! Encoder capability detection.
//!
//! The UI runs `ffmpeg -encoders` once and feeds the text output to
//! [`detect_encoders`]. Everything else in this module is pure and testable.

use std::fmt;

use crate::config::{HardwareAcceleration, VideoCodec};

/// The video encoders Tricycle knows how to drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HardwareEncoder {
    LibX264,
    LibX265,
    H264Nvenc,
    HevcNvenc,
    H264Qsv,
    HevcQsv,
    H264VideoToolbox,
    HevcVideoToolbox,
}

impl HardwareEncoder {
    /// The ffmpeg encoder name.
    pub fn name(self) -> &'static str {
        match self {
            Self::LibX264 => "libx264",
            Self::LibX265 => "libx265",
            Self::H264Nvenc => "h264_nvenc",
            Self::HevcNvenc => "hevc_nvenc",
            Self::H264Qsv => "h264_qsv",
            Self::HevcQsv => "hevc_qsv",
            Self::H264VideoToolbox => "h264_videotoolbox",
            Self::HevcVideoToolbox => "hevc_videotoolbox",
        }
    }

    /// The codec this encoder produces.
    pub fn codec(self) -> VideoCodec {
        match self {
            Self::LibX264 | Self::H264Nvenc | Self::H264Qsv | Self::H264VideoToolbox => {
                VideoCodec::Avc
            }
            Self::LibX265 | Self::HevcNvenc | Self::HevcQsv | Self::HevcVideoToolbox => {
                VideoCodec::Hevc
            }
        }
    }

    /// The acceleration family this encoder belongs to.
    pub fn acceleration(self) -> HardwareAcceleration {
        match self {
            Self::LibX264 | Self::LibX265 => HardwareAcceleration::None,
            Self::H264Nvenc | Self::HevcNvenc => HardwareAcceleration::Nvenc,
            Self::H264Qsv | Self::HevcQsv => HardwareAcceleration::Qsv,
            Self::H264VideoToolbox | Self::HevcVideoToolbox => HardwareAcceleration::VideoToolbox,
        }
    }

    /// Whether this encoder uses dedicated hardware.
    pub fn is_hardware(self) -> bool {
        self.acceleration() != HardwareAcceleration::None
    }

    /// The software encoder for a codec.
    pub fn software(codec: VideoCodec) -> Self {
        match codec {
            VideoCodec::Avc => Self::LibX264,
            VideoCodec::Hevc => Self::LibX265,
        }
    }
}

impl fmt::Display for HardwareEncoder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Which encoders the local ffmpeg build provides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct EncoderSupport {
    pub libx264: bool,
    pub libx265: bool,
    pub h264_nvenc: bool,
    pub hevc_nvenc: bool,
    pub h264_qsv: bool,
    pub hevc_qsv: bool,
    pub h264_videotoolbox: bool,
    pub hevc_videotoolbox: bool,
}

impl EncoderSupport {
    /// Whether a specific encoder is available.
    pub fn has(&self, encoder: HardwareEncoder) -> bool {
        match encoder {
            HardwareEncoder::LibX264 => self.libx264,
            HardwareEncoder::LibX265 => self.libx265,
            HardwareEncoder::H264Nvenc => self.h264_nvenc,
            HardwareEncoder::HevcNvenc => self.hevc_nvenc,
            HardwareEncoder::H264Qsv => self.h264_qsv,
            HardwareEncoder::HevcQsv => self.hevc_qsv,
            HardwareEncoder::H264VideoToolbox => self.h264_videotoolbox,
            HardwareEncoder::HevcVideoToolbox => self.hevc_videotoolbox,
        }
    }

    fn set(&mut self, encoder: HardwareEncoder) {
        match encoder {
            HardwareEncoder::LibX264 => self.libx264 = true,
            HardwareEncoder::LibX265 => self.libx265 = true,
            HardwareEncoder::H264Nvenc => self.h264_nvenc = true,
            HardwareEncoder::HevcNvenc => self.hevc_nvenc = true,
            HardwareEncoder::H264Qsv => self.h264_qsv = true,
            HardwareEncoder::HevcQsv => self.hevc_qsv = true,
            HardwareEncoder::H264VideoToolbox => self.h264_videotoolbox = true,
            HardwareEncoder::HevcVideoToolbox => self.hevc_videotoolbox = true,
        }
    }

    /// All encoders that are available, in a stable order.
    pub fn available(&self) -> Vec<HardwareEncoder> {
        ALL_ENCODERS
            .iter()
            .copied()
            .filter(|encoder| self.has(*encoder))
            .collect()
    }

    /// Picks an encoder for `codec`.
    ///
    /// * [`HardwareAcceleration::None`] always selects the software encoder.
    /// * A specific accelerator returns `None` when it is unavailable (the
    ///   caller decides whether to fall back).
    /// * [`HardwareAcceleration::Auto`] prefers NVENC, then VideoToolbox, then
    ///   Quick Sync, then software.
    pub fn select(
        &self,
        codec: VideoCodec,
        requested: HardwareAcceleration,
    ) -> Option<HardwareEncoder> {
        let software = HardwareEncoder::software(codec);

        match requested {
            HardwareAcceleration::None => self.has(software).then_some(software),
            HardwareAcceleration::Nvenc => {
                let encoder = match codec {
                    VideoCodec::Avc => HardwareEncoder::H264Nvenc,
                    VideoCodec::Hevc => HardwareEncoder::HevcNvenc,
                };
                self.has(encoder).then_some(encoder)
            }
            HardwareAcceleration::Qsv => {
                let encoder = match codec {
                    VideoCodec::Avc => HardwareEncoder::H264Qsv,
                    VideoCodec::Hevc => HardwareEncoder::HevcQsv,
                };
                self.has(encoder).then_some(encoder)
            }
            HardwareAcceleration::VideoToolbox => {
                let encoder = match codec {
                    VideoCodec::Avc => HardwareEncoder::H264VideoToolbox,
                    VideoCodec::Hevc => HardwareEncoder::HevcVideoToolbox,
                };
                self.has(encoder).then_some(encoder)
            }
            HardwareAcceleration::Auto => {
                let hardware: &[HardwareEncoder] = match codec {
                    VideoCodec::Avc => &[
                        HardwareEncoder::H264Nvenc,
                        HardwareEncoder::H264VideoToolbox,
                        HardwareEncoder::H264Qsv,
                    ],
                    VideoCodec::Hevc => &[
                        HardwareEncoder::HevcNvenc,
                        HardwareEncoder::HevcVideoToolbox,
                        HardwareEncoder::HevcQsv,
                    ],
                };
                hardware
                    .iter()
                    .copied()
                    .find(|encoder| self.has(*encoder))
                    .or_else(|| self.has(software).then_some(software))
            }
        }
    }
}

/// Every encoder in a stable order (software first).
pub const ALL_ENCODERS: &[HardwareEncoder] = &[
    HardwareEncoder::LibX264,
    HardwareEncoder::LibX265,
    HardwareEncoder::H264Nvenc,
    HardwareEncoder::HevcNvenc,
    HardwareEncoder::H264Qsv,
    HardwareEncoder::HevcQsv,
    HardwareEncoder::H264VideoToolbox,
    HardwareEncoder::HevcVideoToolbox,
];

/// Parses the output of `ffmpeg -encoders`.
///
/// Only video encoders are considered; the function is deliberately tolerant
/// of header lines and unknown encoders.
pub fn detect_encoders(ffmpeg_encoders_output: &str) -> EncoderSupport {
    let mut support = EncoderSupport::default();

    for line in ffmpeg_encoders_output.lines() {
        let mut parts = line.split_whitespace();
        let Some(flags) = parts.next() else {
            continue;
        };
        let Some(name) = parts.next() else {
            continue;
        };

        // ffmpeg prints ` V....D name ...`; the first flag is the media type.
        if !flags.starts_with('V') {
            continue;
        }

        let encoder = match name {
            "libx264" => HardwareEncoder::LibX264,
            "libx265" => HardwareEncoder::LibX265,
            "h264_nvenc" => HardwareEncoder::H264Nvenc,
            "hevc_nvenc" => HardwareEncoder::HevcNvenc,
            "h264_qsv" => HardwareEncoder::H264Qsv,
            "hevc_qsv" => HardwareEncoder::HevcQsv,
            "h264_videotoolbox" => HardwareEncoder::H264VideoToolbox,
            "hevc_videotoolbox" => HardwareEncoder::HevcVideoToolbox,
            _ => continue,
        };

        support.set(encoder);
    }

    support
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENCODERS_OUTPUT: &str = "\
Encoders:
 V..... = Video
 A..... = Audio
 S..... = Subtitle
 .F.... = Frame-level multithreading
 ..S... = Slice-level multithreading
 ...X.. = Codec is experimental
 ....B. = Supports draw_horiz_band
 .....D = Supports direct rendering method 1
 ------
 V....D libx264              libx264 H.264 / AVC / MPEG-4 AVC / MPEG-4 part 10 (codec h264)
 V....D libx265              libx265 H.265 / HEVC (codec hevc)
 V....D h264_nvenc           NVIDIA NVENC H.264 encoder (codec h264)
 V....D hevc_nvenc           NVIDIA NVENC hevc encoder (codec hevc)
 V....D h264_qsv             H.264 video encoder (Intel Quick Sync Video) (codec h264)
 V....D hevc_qsv             HEVC (Intel Quick Sync Video acceleration) (codec hevc)
 V....D h264_videotoolbox    VideoToolbox H.264 Encoder (codec h264)
 V....D hevc_videotoolbox    VideoToolbox H.265 Encoder (codec hevc)
 A....D aac                  AAC (Advanced Audio Coding)
 A....D ac3                  ATSC A/52A (AC-3)
 S....D subrip               SubRip subtitle
";

    #[test]
    fn detects_video_encoders_only() {
        let support = detect_encoders(ENCODERS_OUTPUT);

        assert!(support.libx264);
        assert!(support.libx265);
        assert!(support.h264_nvenc);
        assert!(support.hevc_nvenc);
        assert!(support.h264_qsv);
        assert!(support.hevc_qsv);
        assert!(support.h264_videotoolbox);
        assert!(support.hevc_videotoolbox);
        assert_eq!(support.available().len(), 8);
    }

    #[test]
    fn ignores_headers_and_unknown_encoders() {
        let support = detect_encoders(ENCODERS_OUTPUT);
        // aac/subrip lines must not set any video flag
        let empty = detect_encoders("Encoders:\n A....D aac  AAC\n S....D subrip  SubRip\n");
        assert_eq!(empty, EncoderSupport::default());
        assert_eq!(support, detect_encoders(ENCODERS_OUTPUT));
    }

    #[test]
    fn empty_output_detects_nothing() {
        assert_eq!(detect_encoders(""), EncoderSupport::default());
    }

    #[test]
    fn selects_software_encoders() {
        let support = detect_encoders(ENCODERS_OUTPUT);

        assert_eq!(
            support.select(VideoCodec::Avc, HardwareAcceleration::None),
            Some(HardwareEncoder::LibX264)
        );
        assert_eq!(
            support.select(VideoCodec::Hevc, HardwareAcceleration::None),
            Some(HardwareEncoder::LibX265)
        );
    }

    #[test]
    fn selects_requested_hardware_encoders() {
        let support = detect_encoders(ENCODERS_OUTPUT);

        assert_eq!(
            support.select(VideoCodec::Avc, HardwareAcceleration::Nvenc),
            Some(HardwareEncoder::H264Nvenc)
        );
        assert_eq!(
            support.select(VideoCodec::Hevc, HardwareAcceleration::Nvenc),
            Some(HardwareEncoder::HevcNvenc)
        );
        assert_eq!(
            support.select(VideoCodec::Avc, HardwareAcceleration::Qsv),
            Some(HardwareEncoder::H264Qsv)
        );
        assert_eq!(
            support.select(VideoCodec::Hevc, HardwareAcceleration::VideoToolbox),
            Some(HardwareEncoder::HevcVideoToolbox)
        );
    }

    #[test]
    fn missing_requested_hardware_returns_none() {
        let support = detect_encoders(" V....D libx264  libx264 (codec h264)\n");

        assert_eq!(
            support.select(VideoCodec::Avc, HardwareAcceleration::Nvenc),
            None
        );
        assert_eq!(
            support.select(VideoCodec::Hevc, HardwareAcceleration::Qsv),
            None
        );
        assert_eq!(
            support.select(VideoCodec::Avc, HardwareAcceleration::VideoToolbox),
            None
        );
    }

    #[test]
    fn auto_prefers_hardware_then_falls_back() {
        let support = detect_encoders(ENCODERS_OUTPUT);
        assert_eq!(
            support.select(VideoCodec::Avc, HardwareAcceleration::Auto),
            Some(HardwareEncoder::H264Nvenc)
        );

        let qsv_only = detect_encoders(
            " V....D h264_qsv  H.264 QSV (codec h264)\n V....D libx264  libx264 (codec h264)\n",
        );
        assert_eq!(
            qsv_only.select(VideoCodec::Avc, HardwareAcceleration::Auto),
            Some(HardwareEncoder::H264Qsv)
        );

        let software_only = detect_encoders(" V....D libx264  libx264 (codec h264)\n");
        assert_eq!(
            software_only.select(VideoCodec::Avc, HardwareAcceleration::Auto),
            Some(HardwareEncoder::LibX264)
        );

        let nothing = EncoderSupport::default();
        assert_eq!(
            nothing.select(VideoCodec::Avc, HardwareAcceleration::Auto),
            None
        );
    }

    #[test]
    fn encoder_metadata() {
        assert_eq!(HardwareEncoder::HevcNvenc.name(), "hevc_nvenc");
        assert_eq!(HardwareEncoder::HevcNvenc.to_string(), "hevc_nvenc");
        assert_eq!(HardwareEncoder::HevcNvenc.codec(), VideoCodec::Hevc);
        assert_eq!(
            HardwareEncoder::HevcNvenc.acceleration(),
            HardwareAcceleration::Nvenc
        );
        assert!(HardwareEncoder::HevcNvenc.is_hardware());
        assert!(!HardwareEncoder::LibX265.is_hardware());
        assert_eq!(
            HardwareEncoder::software(VideoCodec::Hevc),
            HardwareEncoder::LibX265
        );
    }
}
