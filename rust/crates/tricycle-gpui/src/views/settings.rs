//! Encoding settings panel, bound directly to `tricycle-core` config types.

use gpui::{Context, IntoElement, SharedString, div, prelude::*, px};
use tricycle_core::config::{
    AudioCodec, AudioMixdown, HardwareAcceleration, RateControl, Resolution, SubtitleMode,
    ToneMap, VideoCodec,
};

use crate::{
    app::{EncoderDetection, Field, TricycleApp},
    i18n::Msg,
    widgets,
};

pub fn render(app: &mut TricycleApp, cx: &mut Context<TricycleApp>) -> impl IntoElement + use<> {
    let lang = app.lang;
    let mut body = widgets::card_body();

    // --- Video codec -----------------------------------------------------
    body = body.child(labeled(
        Msg::VideoCodec.tr(lang),
        widgets::chip_group(
            cx,
            "video-codec",
            [VideoCodec::Avc, VideoCodec::Hevc]
                .into_iter()
                .map(|codec| (codec, SharedString::from(codec.label()))),
            &app.video.codec,
            |app, codec| app.video.codec = codec,
        ),
    ));

    // --- Rate control ----------------------------------------------------
    let quality = app
        .video
        .rate_control
        .quality()
        .map(i32::from)
        .unwrap_or(23);
    let bitrate = app.video.rate_control.bitrate_kbps();
    body = body.child(widgets::slider(
        cx,
        "quality",
        Msg::Quality.tr(lang),
        quality,
        1,
        51,
        17,
        format!("CRF {quality}"),
        |app, value| {
            app.video.rate_control = RateControl::Quality(value.clamp(1, 51) as u8);
        },
    ));
    body = body.child(widgets::toggle(
        cx,
        "bitrate-limit",
        Msg::BitrateLimit.tr(lang),
        bitrate.is_some(),
        move |app, on| {
            app.video.rate_control = if on {
                RateControl::AverageBitrate(bitrate.unwrap_or(6000))
            } else {
                RateControl::Quality(quality.clamp(1, 51) as u8)
            };
        },
    ));
    if let Some(kbps) = bitrate {
        body = body.child(widgets::slider(
            cx,
            "bitrate",
            "kbps",
            kbps as i32,
            500,
            40000,
            16,
            format!("{kbps} kbps"),
            |app, value| {
                app.video.rate_control = RateControl::AverageBitrate(value.max(1) as u32);
            },
        ));
    }

    // --- Resolution / crop ----------------------------------------------
    let resolution = labeled(
        Msg::ResolutionLabel.tr(lang),
        widgets::chip_group(
            cx,
            "resolution",
            [
                (None, "Source"),
                (Some(Resolution::new(3840, 2160)), "2160p"),
                (Some(Resolution::new(1920, 1080)), "1080p"),
                (Some(Resolution::new(1280, 720)), "720p"),
                (Some(Resolution::new(854, 480)), "480p"),
            ]
            .into_iter()
            .map(|(resolution, label)| (resolution, SharedString::from(label))),
            &app.video.resolution,
            |app, resolution| app.video.resolution = resolution,
        ),
    );
    let mut crop_choices: Vec<(tricycle_core::config::CropConfig, SharedString)> = vec![
        (tricycle_core::config::CropConfig::None, "None".into()),
        (tricycle_core::config::CropConfig::Auto, "Auto".into()),
        (
            tricycle_core::config::CropConfig::AspectRatio(16.0 / 9.0),
            "16:9".into(),
        ),
        (
            tricycle_core::config::CropConfig::AspectRatio(4.0 / 3.0),
            "4:3".into(),
        ),
        (
            tricycle_core::config::CropConfig::AspectRatio(1.0),
            "1:1".into(),
        ),
        (
            tricycle_core::config::CropConfig::AspectRatio(9.0 / 16.0),
            "9:16".into(),
        ),
    ];
    if matches!(app.video.crop, tricycle_core::config::CropConfig::Detected(_)) {
        crop_choices.insert(2, (app.video.crop, Msg::Detected.tr(lang).into()));
    }
    let mut crop = labeled(
        Msg::Crop.tr(lang),
        widgets::chip_group(
            cx,
            "crop",
            crop_choices,
            &app.video.crop,
            |app, crop| app.video.crop = crop,
        ),
    );
    if app.crop_detecting {
        crop = crop.child(
            div()
                .text_xs()
                .text_color(crate::theme::accent())
                .child(Msg::CropDetecting.tr(lang)),
        );
    } else if let tricycle_core::config::CropConfig::Detected(parameters) = app.video.crop {
        crop = crop.child(
            div()
                .text_xs()
                .text_color(crate::theme::text_muted())
                .child(SharedString::from(format!(
                    "top {} · right {} · bottom {} · left {}",
                    parameters.top, parameters.right, parameters.bottom, parameters.left
                ))),
        );
    }
    body = body.child(widgets::two_col(resolution, crop));

    // --- Audio -----------------------------------------------------------
    let audio_codec = labeled(
        Msg::AudioCodec.tr(lang),
        widgets::chip_group(
            cx,
            "audio-codec",
            [
                AudioCodec::Aac,
                AudioCodec::Ac3,
                AudioCodec::TrueHd,
                AudioCodec::Dts,
                AudioCodec::DtsHd,
                AudioCodec::Copy,
            ]
            .into_iter()
            .map(|codec| (codec, SharedString::from(codec.label()))),
            &app.audio.codec,
            |app, codec| app.audio.codec = codec,
        ),
    );
    let mixdown = labeled(
        Msg::AudioMixdown.tr(lang),
        widgets::chip_group(
            cx,
            "audio-mixdown",
            [
                AudioMixdown::Mono,
                AudioMixdown::Stereo,
                AudioMixdown::Surround51,
                AudioMixdown::Surround71,
            ]
            .into_iter()
            .map(|mixdown| (mixdown, SharedString::from(mixdown.label()))),
            &app.audio.mixdown,
            |app, mixdown| app.audio.mixdown = mixdown,
        ),
    );
    body = body.child(widgets::two_col(audio_codec, mixdown));

    // --- Hardware / tone mapping ----------------------------------------
    let support = app.encoder_support().copied();
    let codec = app.video.codec;
    let requested_hardware = app.video.hardware;
    let hardware_options = [
        HardwareAcceleration::None,
        HardwareAcceleration::Auto,
        HardwareAcceleration::Nvenc,
        HardwareAcceleration::Qsv,
        HardwareAcceleration::VideoToolbox,
    ]
    .into_iter()
    .map(|hardware| {
        let mut label = SharedString::from(hardware.label());
        let mut enabled = true;
        if let Some(support) = support
            && matches!(
                hardware,
                HardwareAcceleration::Nvenc
                    | HardwareAcceleration::Qsv
                    | HardwareAcceleration::VideoToolbox
            )
            && support.select(codec, hardware).is_none()
        {
            enabled = false;
            label = SharedString::from(format!(
                "{} ({})",
                hardware.label(),
                Msg::Unavailable.tr(lang)
            ));
        }
        (hardware, label, enabled)
    });
    let mut hardware = labeled(
        Msg::HardwareAcceleration.tr(lang),
        widgets::chip_group_items(
            cx,
            "hardware",
            hardware_options,
            &app.video.hardware,
            |app, hardware| app.video.hardware = hardware,
        ),
    );
    let detection_hint = match &app.encoder_detection {
        EncoderDetection::Detecting => Some((
            SharedString::from(Msg::DetectingEncoders.tr(lang)),
            crate::theme::accent(),
        )),
        EncoderDetection::Unavailable(error) => Some((
            SharedString::from(format!(
                "{} {}",
                Msg::EncoderDetectionUnavailable.tr(lang),
                error
            )),
            crate::theme::danger(),
        )),
        EncoderDetection::Ready(support) => Some((
            SharedString::from(crate::app::encoder_label(
                support,
                codec,
                requested_hardware,
            )),
            crate::theme::text_muted(),
        )),
    };
    if let Some((hint, color)) = detection_hint {
        hardware = hardware.child(div().text_xs().text_color(color).child(hint));
    }
    let tone_map = labeled(
        Msg::ToneMap.tr(lang),
        widgets::chip_group(
            cx,
            "tone-map",
            [
                (ToneMap::None, "None"),
                (ToneMap::Auto, "Auto"),
                (ToneMap::HdrToSdr, "HDR→SDR"),
            ]
            .into_iter()
            .map(|(tone, label)| (tone, SharedString::from(label))),
            &app.video.tone_map,
            |app, tone| app.video.tone_map = tone,
        ),
    );
    body = body.child(widgets::two_col(hardware, tone_map));

    // --- Subtitles / toggles ---------------------------------------------
    let subtitles = labeled(
        Msg::Subtitles.tr(lang),
        widgets::chip_group(
            cx,
            "subtitles",
            [
                (SubtitleMode::None, "None"),
                (SubtitleMode::All, "All"),
                (SubtitleMode::ForcedOnly, "Forced"),
            ]
            .into_iter()
            .map(|(mode, label)| (mode, SharedString::from(label))),
            &app.subtitles.mode,
            |app, mode| app.subtitles.mode = mode,
        ),
    );
    let toggles = div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(widgets::toggle(
            cx,
            "denoise",
            Msg::Denoise.tr(lang),
            app.video.denoise,
            |app, on| app.video.denoise = on,
        ))
        .child(widgets::toggle(
            cx,
            "audio-copy",
            Msg::AudioCopy.tr(lang),
            app.audio.codec == AudioCodec::Copy,
            |app, on| {
                app.audio.codec = if on {
                    AudioCodec::Copy
                } else {
                    AudioCodec::Aac
                };
            },
        ));
    body = body.child(widgets::two_col(subtitles, toggles));

    // --- Trim ------------------------------------------------------------
    let trim_start = labeled(
        Msg::TrimStart.tr(lang),
        widgets::text_field(
            cx,
            "trim-start",
            &app.trim_start,
            "0",
            app.is_field_focused(Field::TrimStart),
            |app| app.focus_field(Field::TrimStart),
        ),
    );
    let trim_end = labeled(
        Msg::TrimEnd.tr(lang),
        widgets::text_field(
            cx,
            "trim-end",
            &app.trim_end,
            "end",
            app.is_field_focused(Field::TrimEnd),
            |app| app.focus_field(Field::TrimEnd),
        ),
    );
    body = body.child(widgets::two_col(trim_start, trim_end));

    // --- Tags ------------------------------------------------------------
    body = body.child(labeled(
        Msg::Tags.tr(lang),
        widgets::text_field(
            cx,
            "tags",
            &app.tags,
            Msg::TagsPlaceholder.tr(lang),
            app.is_field_focused(Field::Tags),
            |app| app.focus_field(Field::Tags),
        ),
    ));

    widgets::card(Msg::Settings.tr(lang)).child(body)
}

fn labeled(label: &'static str, control: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .min_w_0()
        .child(
            div()
                .text_xs()
                .text_color(crate::theme::text_muted())
                .child(label),
        )
        .child(control)
}
