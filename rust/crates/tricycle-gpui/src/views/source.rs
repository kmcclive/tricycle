//! Source selection and media summary panel.

use gpui::{Context, IntoElement, SharedString, div, prelude::*, px};
use tricycle_core::job::format_timestamp;

use crate::{
    app::{Field, ProbeState, TricycleApp, format_size},
    i18n::Msg,
    theme, widgets,
};

pub fn render(app: &mut TricycleApp, cx: &mut Context<TricycleApp>) -> impl IntoElement + use<> {
    let lang = app.lang;
    let path_field = widgets::text_field(
        cx,
        "source-path",
        &app.source_path,
        Msg::SourcePathPlaceholder.tr(lang),
        app.is_field_focused(Field::SourcePath),
        |app| app.focus_field(Field::SourcePath),
    );
    let open_button = widgets::button(
        "open-source",
        Msg::OpenSource.tr(lang),
        widgets::ButtonKind::Primary,
        true,
        cx.listener(TricycleApp::on_open_source),
    );

    let details = match &app.probe {
        ProbeState::Idle => div()
            .text_sm()
            .text_color(theme::text_muted())
            .child(Msg::NoSource.tr(lang))
            .into_any_element(),
        ProbeState::Probing => div()
            .text_sm()
            .text_color(theme::accent())
            .child(Msg::Probing.tr(lang))
            .into_any_element(),
        ProbeState::Failed(message) => div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .text_sm()
                    .text_color(theme::danger())
                    .child(Msg::StatusProbeFailed.tr(lang)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child(SharedString::from(message.clone())),
            )
            .into_any_element(),
        ProbeState::Ready(media) => {
            let mut facts = div().flex().flex_wrap().gap(px(6.));
            facts = facts.child(fact(Msg::Duration.tr(lang), duration_label(media)));
            if let Some(video) = media.primary_video() {
                facts = facts.child(fact(Msg::Resolution.tr(lang), video.dimensions()));
                let mut video_label = video.codec.clone();
                if video.bit_depth > 0 {
                    video_label.push_str(&format!(" · {} bit", video.bit_depth));
                }
                video_label.push_str(&format!(" · {}", video.dynamic_range.label()));
                facts = facts.child(fact(Msg::VideoLabel.tr(lang), video_label));
            }
            if let Some(audio) = media.primary_audio() {
                facts = facts.child(fact(
                    Msg::AudioLabel.tr(lang),
                    format!("{} · {} ch", audio.codec, audio.channels),
                ));
            }
            facts = facts.child(fact(Msg::Container.tr(lang), media.format_name.clone()));
            if media.size_bytes > 0 {
                facts = facts.child(fact(Msg::Size.tr(lang), format_size(media.size_bytes)));
            }
            facts.into_any_element()
        }
    };

    widgets::card(Msg::Source.tr(lang)).child(
        widgets::card_body()
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().child(path_field))
                    .child(open_button),
            )
            .child(details),
    )
}

fn duration_label(media: &tricycle_core::media::MediaInfo) -> String {
    let text = format_timestamp(media.duration);
    text.strip_suffix(".000").unwrap_or(&text).to_string()
}

fn fact(label: &'static str, value: String) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(5.))
        .px(px(8.))
        .h(px(22.))
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::panel_alt())
        .text_xs()
        .child(div().text_color(theme::text_muted()).child(label))
        .child(
            div()
                .text_color(theme::text())
                .child(SharedString::from(value)),
        )
}
