//! Composed sections of the Tricycle main window.

pub mod queue;
pub mod settings;
pub mod source;

use gpui::{
    ClickEvent, Context, ElementId, FontWeight, IntoElement, div, prelude::*, px,
};

use crate::{app::TricycleApp, i18n::Language, theme};

/// Window header: product name, subtitle and the language selector.
pub fn header(app: &mut TricycleApp, cx: &mut Context<TricycleApp>) -> impl IntoElement + use<> {
    let lang = app.lang;
    let language_chips = div().flex().items_center().gap(px(4.)).children(
        Language::ALL.iter().map(|language| {
            let language = *language;
            let active = lang == language;
            div()
                .id(ElementId::Name(
                    format!("language-{}", language.code()).into(),
                ))
                .flex()
                .items_center()
                .justify_center()
                .h(px(24.))
                .px(px(9.))
                .rounded(px(theme::RADIUS_SM))
                .bg(if active {
                    theme::accent()
                } else {
                    theme::panel_alt()
                })
                .text_color(if active {
                    gpui::white()
                } else {
                    theme::text_muted()
                })
                .text_sm()
                .cursor_pointer()
                .hover(|style| style.bg(theme::surface_hover()))
                .on_click(cx.listener(move |app, event: &ClickEvent, window, cx| {
                    app.on_language_chip(language, event, window, cx);
                }))
                .child(language.native_name())
        }),
    );

    div()
        .flex()
        .items_center()
        .justify_between()
        .h(px(48.))
        .px(px(16.))
        .flex_shrink_0()
        .bg(theme::panel())
        .border_b_1()
        .border_color(theme::border())
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .w(px(6.))
                        .h(px(22.))
                        .rounded(px(3.))
                        .bg(theme::accent()),
                )
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::BOLD)
                        .child("Tricycle"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child("GPUI · Rust rewrite"),
                ),
        )
        .child(language_chips)
}

/// Bottom status bar: current message, portable-mode flag and settings path.
pub fn status_bar(app: &mut TricycleApp, _cx: &mut Context<TricycleApp>) -> impl IntoElement + use<> {
    let portable_label = format!("{}: {}", app.t(crate::i18n::Msg::PortableMode), app.portable);
    let portable_color = if app.portable {
        theme::warning()
    } else {
        theme::success()
    };
    let settings_label = format!("{}: {}", app.t(crate::i18n::Msg::SettingsPath), app.settings_path);

    div()
        .flex()
        .items_center()
        .justify_between()
        .h(px(26.))
        .px(px(12.))
        .flex_shrink_0()
        .border_t_1()
        .border_color(theme::border())
        .bg(theme::panel())
        .text_xs()
        .text_color(theme::text_muted())
        .child(div().child(app.status.clone()))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(14.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(
                            div()
                                .w(px(6.))
                                .h(px(6.))
                                .rounded(px(3.))
                                .bg(portable_color),
                        )
                        .child(portable_label),
                )
                .child(settings_label),
        )
}
