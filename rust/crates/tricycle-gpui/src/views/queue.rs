//! Queue panel: actions, overall progress and per-job rows.

use gpui::{
    ClickEvent, Context, FontWeight, IntoElement, SharedString, div, prelude::*, px,
};
use tricycle_core::{
    job::{JobId, JobStatus},
    queue::QueuedJob,
};

use crate::{
    app::{JobOrigin, TricycleApp},
    i18n::{Language, Msg},
    theme, widgets,
};

pub fn render(app: &mut TricycleApp, cx: &mut Context<TricycleApp>) -> impl IntoElement + use<> {
    let lang = app.lang;
    let (queued, running, completed, failed, cancelled) = app.queue.counts();
    let total = app.queue.len();
    let overall = app.overall_progress();

    let actions = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(widgets::button(
            "add-to-queue",
            Msg::AddToQueue.tr(lang),
            widgets::ButtonKind::Secondary,
            true,
            cx.listener(TricycleApp::on_add_to_queue),
        ))
        .child(widgets::button(
            "start-queue",
            Msg::Start.tr(lang),
            widgets::ButtonKind::Primary,
            !app.running,
            cx.listener(TricycleApp::on_start),
        ))
        .child(widgets::button(
            "stop-queue",
            Msg::Stop.tr(lang),
            widgets::ButtonKind::Danger,
            app.running,
            cx.listener(TricycleApp::on_stop),
        ));

    let counts = format!(
        "{} {} · {} {} · {} {} · {} {} · {} {}",
        queued,
        Msg::Queued.tr(lang),
        running,
        Msg::Running.tr(lang),
        completed,
        Msg::Completed.tr(lang),
        failed,
        Msg::Failed.tr(lang),
        cancelled,
        Msg::Cancelled.tr(lang),
    );

    let progress_header = div()
        .flex()
        .items_center()
        .justify_between()
        .text_xs()
        .text_color(theme::text_muted())
        .child(Msg::OverallProgress.tr(lang))
        .child(SharedString::from(format!(
            "{completed}/{total} · {:.0}%",
            overall * 100.0
        )));

    let mut rows = Vec::new();
    for entry in app.queue.jobs() {
        rows.push(job_row(app, entry, cx));
    }
    let list: gpui::AnyElement = if rows.is_empty() {
        div()
            .flex()
            .items_center()
            .justify_center()
            .py(px(24.))
            .text_sm()
            .text_color(theme::text_muted())
            .child(Msg::QueueEmpty.tr(lang))
            .into_any_element()
    } else {
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .children(rows)
            .into_any_element()
    };

    div()
        .flex()
        .flex_col()
        .w(px(440.))
        .flex_shrink_0()
        .min_h_0()
        .rounded(px(theme::RADIUS))
        .border_1()
        .border_color(theme::border())
        .bg(theme::panel())
        .overflow_hidden()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(px(14.))
                .py(px(8.))
                .border_b_1()
                .border_color(theme::border())
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(Msg::QueueTitle.tr(lang)),
                )
                .child(actions),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .px(px(14.))
                .pt(px(10.))
                .pb(px(8.))
                .child(progress_header)
                .child(widgets::progress_bar(overall, theme::accent(), 6.0))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child(SharedString::from(counts)),
                ),
        )
        .child(
            div()
                .id("queue-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(14.))
                .pb(px(12.))
                .child(list),
        )
}

fn job_row(
    app: &TricycleApp,
    entry: &QueuedJob,
    cx: &mut Context<TricycleApp>,
) -> impl IntoElement + use<> {
    let lang = app.lang;
    let id = entry.id();
    let status = entry.status.clone();
    let progress = app.job_progress(id, &status);
    let status_color = status_color(&status);
    let can_retry = matches!(status, JobStatus::Failed { .. } | JobStatus::Cancelled);
    let can_remove = status != JobStatus::Running;

    let job = &entry.job;
    let mut summary = vec![job.video.codec.label().to_string()];
    summary.push(match job.video.rate_control {
        tricycle_core::config::RateControl::Quality(quality) => format!("CRF {quality}"),
        tricycle_core::config::RateControl::AverageBitrate(kbps) => format!("{kbps} kbps"),
    });
    if let Some(resolution) = job.video.resolution {
        summary.push(resolution.to_string());
    }
    summary.push(job.video_encoder().name().to_string());
    let summary = summary.join(" · ");
    let destination = crate::app::file_name(&job.destination);

    let mut controls = div().flex().items_center().gap(px(4.));
    if can_retry {
        controls = controls.child(widgets::button(
            "job-retry",
            Msg::Retry.tr(lang),
            widgets::ButtonKind::Ghost,
            true,
            cx.listener(move |app, _: &ClickEvent, _, cx| {
                app.retry_job(id);
                cx.notify();
            }),
        ));
    }
    if can_remove {
        controls = controls.child(widgets::button(
            "job-remove",
            Msg::Remove.tr(lang),
            widgets::ButtonKind::Ghost,
            true,
            cx.listener(move |app, _: &ClickEvent, _, cx| {
                app.remove_job(id);
                cx.notify();
            }),
        ));
    }

    let failure = match &status {
        JobStatus::Failed { message } => Some(message.clone()),
        _ => None,
    };

    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .p(px(8.))
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::panel_alt())
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .min_w_0()
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme::text())
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .overflow_hidden()
                                .child(SharedString::from(crate::app::file_name(
                                    &job.source,
                                ))),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::text_muted())
                                .child(SharedString::from(job_id_label(
                                    app.job_origin(id),
                                    id,
                                ))),
                        ),
                )
                .child(controls),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .text_xs()
                .child(
                    div()
                        .text_color(status_color)
                        .child(status_label(lang, &status)),
                )
                .child(
                    div()
                        .text_color(theme::text_muted())
                        .child(SharedString::from(format!("{progress:.0}%"))),
                ),
        )
        .child(widgets::progress_bar(
            progress / 100.0,
            status_color,
            4.0,
        ))
        .when_some(
            (app.active == Some(id))
                .then(|| app.active_progress)
                .flatten()
                .map(|progress| crate::app::format_progress(&progress)),
            |this, line| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(theme::accent())
                        .child(SharedString::from(line)),
                )
            },
        )
        .child(
            div()
                .text_xs()
                .text_color(theme::text_muted())
                .whitespace_nowrap()
                .text_ellipsis()
                .overflow_hidden()
                .child(SharedString::from(format!("{summary} → {destination}"))),
        )
        .when_some(failure, |this, message| {
            this.child(
                div()
                    .text_xs()
                    .text_color(theme::danger())
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .overflow_hidden()
                    .child(SharedString::from(message)),
            )
        })
}

/// `#7` or `#7 · title01` for jobs that came from a disc title.
fn job_id_label(origin: Option<&JobOrigin>, id: JobId) -> String {
    match origin {
        Some(origin) => format!("#{} · title{}", id.value(), origin.title_id),
        None => format!("#{}", id.value()),
    }
}

fn status_label(lang: Language, status: &JobStatus) -> &'static str {    match status {
        JobStatus::Queued => Msg::Queued.tr(lang),
        JobStatus::Running => Msg::Running.tr(lang),
        JobStatus::Completed => Msg::Completed.tr(lang),
        JobStatus::Failed { .. } => Msg::Failed.tr(lang),
        JobStatus::Cancelled => Msg::Cancelled.tr(lang),
    }
}

fn status_color(status: &JobStatus) -> gpui::Hsla {
    match status {
        JobStatus::Queued => theme::text_muted(),
        JobStatus::Running => theme::accent(),
        JobStatus::Completed => theme::success(),
        JobStatus::Failed { .. } => theme::danger(),
        JobStatus::Cancelled => theme::warning(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin() -> JobOrigin {
        JobOrigin {
            title_id: "01".into(),
        }
    }

    #[test]
    fn job_id_label_includes_the_title_id() {
        let id = JobId::from_raw(7);
        assert_eq!(job_id_label(None, id), "#7");
        assert_eq!(job_id_label(Some(&origin()), id), "#7 · title01");
    }
}
