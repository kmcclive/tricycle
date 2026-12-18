//! Source selection: typed path, classification, expansion list and the
//! media summary of the probed file.

use std::path::Path;
use std::time::Duration;

use gpui::{
    App, ClickEvent, Context, ElementId, IntoElement, SharedString, Stateful, Window, div,
    prelude::*, px,
};
use tricycle_core::{disc::DiscTitle, job::format_timestamp, source::DiscKind};

use crate::{
    app::{Field, ProbeState, TricycleApp, format_size},
    i18n::{Language, Msg},
    source_input::{SourceInput, SourceInputError, SourceSelection},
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

    let mut body = widgets::card_body()
        .child(
            div()
                .flex()
                .gap(px(8.))
                .child(div().flex_1().min_w_0().child(path_field))
                .child(open_button),
        )
        .when_some(classification_line(lang, app), |this, line| this.child(line))
        .when_some(selection_list(app, cx), |this, list| this.child(list));

    if let Some(path) = &app.probe_path {
        body = body.child(
            div()
                .text_xs()
                .text_color(theme::text_muted())
                .whitespace_nowrap()
                .text_ellipsis()
                .overflow_hidden()
                .child(SharedString::from(format!(
                    "{}: {}",
                    Msg::ProbedFile.tr(lang),
                    path.display()
                ))),
        );
    }

    widgets::card(Msg::Source.tr(lang)).child(body.child(probe_summary(app, lang)))
}

/// One-line classification preview under the path field.
fn classification_line(
    lang: Language,
    app: &TricycleApp,
) -> Option<impl IntoElement + use<>> {
    let result = app.source_kind.as_ref()?;
    let (text, color) = match result {
        Ok(input) => (SharedString::from(kind_label(lang, input)), theme::accent()),
        Err(error) => (
            SharedString::from(match error {
                SourceInputError::Empty => Msg::StatusNeedSource.tr(lang).to_string(),
                SourceInputError::NotFound(path) => {
                    format!("{} {}", Msg::PathNotFound.tr(lang), path.display())
                }
            }),
            theme::danger(),
        ),
    };
    Some(
        div()
            .text_xs()
            .text_color(color)
            .whitespace_nowrap()
            .text_ellipsis()
            .overflow_hidden()
            .child(text),
    )
}

fn kind_label(lang: Language, input: &SourceInput) -> &'static str {
    match input {
        SourceInput::File(_) => Msg::SourceKindFile.tr(lang),
        SourceInput::Folder(_) => Msg::SourceKindFolder.tr(lang),
        SourceInput::Pattern { .. } => Msg::SourceKindPattern.tr(lang),
        SourceInput::Disc {
            kind: DiscKind::Dvd,
            ..
        } => Msg::SourceKindDvd.tr(lang),
        SourceInput::Disc {
            kind: DiscKind::BluRay,
            ..
        } => Msg::SourceKindBluRay.tr(lang),
    }
}

// ---------------------------------------------------------------------------
// Expanded lists
// ---------------------------------------------------------------------------

fn selection_list(
    app: &TricycleApp,
    cx: &mut Context<TricycleApp>,
) -> Option<impl IntoElement + use<>> {
    let lang = app.lang;
    match &app.selection {
        SourceSelection::None => None,
        SourceSelection::Files { files, selected } => {
            let mut rows = Vec::new();
            for (index, file) in files.iter().enumerate() {
                let name = file_name(file);
                let parent = file
                    .parent()
                    .map(|parent| parent.display().to_string())
                    .unwrap_or_default();
                rows.push(selectable_row(
                    ElementId::Name(format!("source-file-{index}").into()),
                    *selected == Some(index),
                    SharedString::from(name),
                    Some(SharedString::from(parent)),
                    cx.listener(move |app, _: &ClickEvent, _, cx| {
                        app.select_file(index, cx);
                    }),
                ));
            }
            Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(list_header(lang, Msg::FilesFound, files.len()))
                    .when(rows.is_empty(), |this| this.child(empty_line(Msg::StatusNoMediaFiles.tr(lang))))
                    .child(
                        div()
                            .id("source-file-list")
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .max_h(px(200.))
                            .overflow_y_scroll()
                            .children(rows),
                    ),
            )
        }
        SourceSelection::Disc {
            kind,
            titles,
            selected,
            ..
        } => {
            let kind_label = match kind {
                DiscKind::Dvd => Msg::SourceKindDvd.tr(lang),
                DiscKind::BluRay => Msg::SourceKindBluRay.tr(lang),
            };
            let mut rows = Vec::new();
            for (index, title) in titles.iter().enumerate() {
                rows.push(title_row(index, title, *selected == Some(index), lang, cx));
            }
            let selected_title = (*selected).and_then(|index| titles.get(index));
            Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child(SharedString::from(format!(
                                "{kind_label} · {}: {}",
                                Msg::TitlesFound.tr(lang),
                                titles.len()
                            ))),
                    )
                    .when(rows.is_empty(), |this| this.child(empty_line(Msg::StatusNoTitles.tr(lang))))
                    .child(
                        div()
                            .id("disc-title-list")
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .max_h(px(180.))
                            .overflow_y_scroll()
                            .children(rows),
                    )
                    .when_some(selected_title, |this, title| {
                        this.child(title_details(title, lang))
                    }),
            )
        }
    }
}

fn title_row(
    index: usize,
    title: &DiscTitle,
    selected: bool,
    lang: Language,
    cx: &mut Context<TricycleApp>,
) -> Stateful<gpui::Div> {
    let duration = title
        .duration
        .map(short_timestamp)
        .unwrap_or_else(|| "--:--".to_string());
    let primary = SharedString::from(format!("{} {} · {}", Msg::Title.tr(lang), title.id, title.name));
    let secondary = SharedString::from(format!(
        "{duration} · {}: {}",
        Msg::Chapters.tr(lang),
        title.chapters.len()
    ));
    selectable_row(
        ElementId::Name(format!("disc-title-{index}").into()),
        selected,
        primary,
        Some(secondary),
        cx.listener(move |app, _: &ClickEvent, _, cx| {
            app.select_disc_title(index, cx);
        }),
    )
}

/// Chapters and files of the selected title.
fn title_details(title: &DiscTitle, lang: Language) -> impl IntoElement + use<> {
    let mut chapters = Vec::new();
    for chapter in &title.chapters {
        chapters.push(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_xs()
                .child(
                    div()
                        .text_color(theme::text())
                        .child(SharedString::from(format_timestamp(chapter.start))),
                )
                .child(
                    div()
                        .text_color(theme::text_muted())
                        .child(SharedString::from(chapter.title.clone())),
                ),
        );
    }

    let mut files = Vec::new();
    for (index, file) in title.files.iter().enumerate() {
        files.push(
            div()
                .text_xs()
                .text_color(theme::text_muted())
                .whitespace_nowrap()
                .text_ellipsis()
                .overflow_hidden()
                .child(SharedString::from(format!(
                    "{}. {}",
                    index + 1,
                    file_name(file)
                ))),
        );
    }

    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .p(px(8.))
        .rounded(px(theme::RADIUS_SM))
        .border_1()
        .border_color(theme::border())
        .child(
            div()
                .text_xs()
                .text_color(theme::text_muted())
                .child(SharedString::from(format!(
                    "{}: {} · {}: {}",
                    Msg::Chapters.tr(lang),
                    title.chapters.len(),
                    Msg::TitleFiles.tr(lang),
                    title.files.len()
                ))),
        )
        .children(chapters)
        .children(files)
}

fn list_header(lang: Language, message: Msg, count: usize) -> impl IntoElement + use<> {
    div()
        .text_xs()
        .text_color(theme::text_muted())
        .child(SharedString::from(format!("{}: {count}", message.tr(lang))))
}

fn empty_line(message: &'static str) -> impl IntoElement + use<> {
    div()
        .py(px(4.))
        .text_xs()
        .text_color(theme::text_muted())
        .child(message)
}

fn selectable_row(
    id: ElementId,
    selected: bool,
    primary: SharedString,
    secondary: Option<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .gap(px(1.))
        .px(px(8.))
        .py(px(4.))
        .rounded(px(theme::RADIUS_SM))
        .border_1()
        .border_color(if selected {
            theme::accent()
        } else {
            theme::border()
        })
        .bg(if selected {
            theme::panel_alt()
        } else {
            theme::panel()
        })
        .cursor_pointer()
        .hover(|style| style.bg(theme::surface_hover()))
        .on_click(on_click)
        .child(
            div()
                .text_sm()
                .text_color(if selected {
                    theme::text()
                } else {
                    theme::text_muted()
                })
                .whitespace_nowrap()
                .text_ellipsis()
                .overflow_hidden()
                .child(primary),
        )
        .when_some(secondary, |this, secondary| {
            this.child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .overflow_hidden()
                    .child(secondary),
            )
        })
}

// ---------------------------------------------------------------------------
// Media summary
// ---------------------------------------------------------------------------

fn probe_summary(app: &TricycleApp, lang: Language) -> impl IntoElement + use<> {
    match &app.probe {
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
            facts = facts.child(fact(Msg::Duration.tr(lang), short_timestamp(media.duration)));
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
    }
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

fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .unwrap_or_else(|| path.display().to_string())
}

/// `HH:MM:SS.mmm` without a trailing `.000`.
fn short_timestamp(duration: Duration) -> String {
    let text = format_timestamp(duration);
    text.strip_suffix(".000").unwrap_or(&text).to_string()
}
