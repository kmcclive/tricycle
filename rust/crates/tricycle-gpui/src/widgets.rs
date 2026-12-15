//! Reusable GPUI widgets for the Tricycle desktop shell.
//!
//! GPUI 0.3.0 does not ship a widget kit, so these are small composed
//! elements built from `div()` primitives. Interactive helpers take the
//! app context so they can attach `cx.listener(...)` handlers directly.

use gpui::{
    App, ClickEvent, Context, CursorStyle, Div, ElementId, FontWeight, Hsla, IntoElement,
    SharedString, Stateful, Window, div, prelude::*, px, relative,
};

use crate::{app::TricycleApp, theme};

// ---------------------------------------------------------------------------
// Buttons
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Secondary,
    Danger,
    Ghost,
}

impl ButtonKind {
    fn colors(self, enabled: bool) -> (Hsla, Hsla, Hsla) {
        if !enabled {
            return (theme::panel_alt(), theme::text_muted(), theme::panel_alt());
        }
        match self {
            ButtonKind::Primary => (theme::accent(), gpui::white(), theme::accent_hover()),
            ButtonKind::Secondary => (theme::panel_alt(), theme::text(), theme::surface_hover()),
            ButtonKind::Danger => (theme::danger(), gpui::white(), theme::danger().opacity(0.85)),
            ButtonKind::Ghost => (theme::panel().opacity(0.0), theme::text_muted(), theme::panel_alt()),
        }
    }
}

/// A flat dark-theme button. `on_click` is only wired up when `enabled`.
pub fn button(
    id: &'static str,
    label: impl Into<SharedString>,
    kind: ButtonKind,
    enabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (bg, fg, hover) = kind.colors(enabled);
    let base = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(30.))
        .px_3()
        .rounded(px(theme::RADIUS_SM))
        .bg(bg)
        .text_color(fg)
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .child(label.into());
    if enabled {
        base.cursor_pointer()
            .hover(move |style| style.bg(hover))
            .on_click(on_click)
    } else {
        base.opacity(0.55)
    }
}

// ---------------------------------------------------------------------------
// Cards
// ---------------------------------------------------------------------------

/// A titled panel. Append content to the returned element.
pub fn card(title: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_col()
        .rounded(px(theme::RADIUS))
        .border_1()
        .border_color(theme::border())
        .bg(theme::panel())
        .overflow_hidden()
        .child(
            div()
                .px(px(14.))
                .py(px(8.))
                .border_b_1()
                .border_color(theme::border())
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text())
                .child(title.into()),
        )
}

/// Body container with consistent padding inside a [`card`].
pub fn card_body() -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .p(px(14.))
        .min_w_0()
}

/// Two equal-width columns.
pub fn two_col(left: impl IntoElement, right: impl IntoElement) -> Div {
    div()
        .flex()
        .gap(px(14.))
        .child(div().flex_1().min_w_0().child(left))
        .child(div().flex_1().min_w_0().child(right))
}

// ---------------------------------------------------------------------------
// Chips (segmented option groups)
// ---------------------------------------------------------------------------

/// A wrap-capable row of selectable chips. Clicking a chip calls `set`.
pub fn chip_group<T>(
    cx: &mut Context<TricycleApp>,
    group: &'static str,
    options: impl IntoIterator<Item = (T, SharedString)>,
    selected: &T,
    set: impl Fn(&mut TricycleApp, T) + Clone + 'static,
) -> Div
where
    T: Clone + PartialEq + 'static,
{
    chip_group_items(
        cx,
        group,
        options.into_iter().map(|(value, label)| (value, label, true)),
        selected,
        set,
    )
}

/// Like [`chip_group`], but each option carries an `enabled` flag. Disabled
/// chips are dimmed and not clickable.
pub fn chip_group_items<T>(
    cx: &mut Context<TricycleApp>,
    group: &'static str,
    options: impl IntoIterator<Item = (T, SharedString, bool)>,
    selected: &T,
    set: impl Fn(&mut TricycleApp, T) + Clone + 'static,
) -> Div
where
    T: Clone + PartialEq + 'static,
{
    let selected = selected.clone();
    let mut chips = Vec::new();
    for (ix, (value, label, enabled)) in options.into_iter().enumerate() {
        let is_selected = value == selected;
        let set = set.clone();
        let chip = div()
            .id(ElementId::Name(format!("{group}-{ix}").into()))
            .flex()
            .items_center()
            .justify_center()
            .h(px(26.))
            .px(px(10.))
            .rounded(px(theme::RADIUS_SM))
            .bg(if is_selected {
                theme::accent()
            } else {
                theme::panel_alt()
            })
            .text_color(if is_selected {
                gpui::white()
            } else {
                theme::text_muted()
            })
            .text_sm();

        let chip = if enabled {
            chip.cursor_pointer()
                .hover(|style| style.bg(theme::surface_hover()))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    set(this, value.clone());
                    cx.notify();
                }))
        } else {
            chip.opacity(0.45)
        };
        chips.push(chip.child(label));
    }
    div().flex().flex_wrap().gap(px(6.)).children(chips)
}

// ---------------------------------------------------------------------------
// Segmented slider
// ---------------------------------------------------------------------------

/// A discrete slider drawn as a row of segments. Each segment maps to a
/// value between `min` and `max`; clicking one calls `set`.
pub fn slider(
    cx: &mut Context<TricycleApp>,
    group: &'static str,
    label: impl Into<SharedString>,
    value: i32,
    min: i32,
    max: i32,
    segments: i32,
    value_text: String,
    set: impl Fn(&mut TricycleApp, i32) + Clone + 'static,
) -> Div {
    let label = label.into();
    let span = (max - min).max(1);
    let last = (segments - 1).max(1);
    let mut segs = Vec::new();
    for i in 0..segments {
        let v = min + (span * i) / last;
        let filled = v <= value;
        let set = set.clone();
        segs.push(
            div()
                .id(ElementId::Name(format!("{group}-seg-{i}").into()))
                .flex_1()
                .h(px(16.))
                .rounded(px(3.))
                .bg(if filled {
                    theme::accent()
                } else {
                    theme::panel_alt()
                })
                .cursor_pointer()
                .hover(|style| style.opacity(0.75))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    set(this, v);
                    cx.notify();
                })),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child(label),
                )
                .child(div().text_xs().text_color(theme::text()).child(value_text)),
        )
        .child(div().flex().items_center().gap(px(2.)).children(segs))
}

// ---------------------------------------------------------------------------
// Toggles
// ---------------------------------------------------------------------------

/// Label + two-state switch.
pub fn toggle(
    cx: &mut Context<TricycleApp>,
    group: &'static str,
    label: impl Into<SharedString>,
    value: bool,
    set: impl Fn(&mut TricycleApp, bool) + Clone + 'static,
) -> Div {
    let label = label.into();
    let track = div()
        .id(ElementId::Name(format!("{group}-toggle").into()))
        .flex()
        .items_center()
        .w(px(34.))
        .h(px(18.))
        .rounded(px(9.))
        .p(px(2.))
        .bg(if value {
            theme::accent()
        } else {
            theme::panel_alt()
        })
        .when(value, |this| this.justify_end())
        .cursor_pointer()
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            set(this, !value);
            cx.notify();
        }))
        .child(
            div()
                .w(px(14.))
                .h(px(14.))
                .rounded(px(7.))
                .bg(gpui::white()),
        );

    div()
        .flex()
        .items_center()
        .justify_between()
        .h(px(26.))
        .child(div().text_sm().text_color(theme::text()).child(label))
        .child(track)
}

// ---------------------------------------------------------------------------
// Text field
// ---------------------------------------------------------------------------

/// A minimal single-line text field. Editing is handled by the root view's
/// key listener; this widget only renders the value and focuses on click.
pub fn text_field(
    cx: &mut Context<TricycleApp>,
    id: &'static str,
    value: &str,
    placeholder: &'static str,
    focused: bool,
    on_focus: impl Fn(&mut TricycleApp) + Clone + 'static,
) -> Stateful<Div> {
    let empty = value.is_empty();
    let display = if focused {
        SharedString::from(format!("{value}|"))
    } else if empty {
        SharedString::from(placeholder)
    } else {
        SharedString::from(value)
    };
    let color = if empty && !focused {
        theme::text_muted()
    } else {
        theme::text()
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .h(px(28.))
        .px(px(8.))
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::panel_alt())
        .border_1()
        .border_color(if focused {
            theme::accent()
        } else {
            theme::border()
        })
        .text_sm()
        .text_color(color)
        .whitespace_nowrap()
        .overflow_hidden()
        .cursor(CursorStyle::IBeam)
        .child(display)
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            on_focus(this);
            window.focus(&this.focus_handle, cx);
            cx.notify();
        }))
}

// ---------------------------------------------------------------------------
// Progress bars
// ---------------------------------------------------------------------------

/// Horizontal progress bar, `fraction` in 0..=1.
pub fn progress_bar(fraction: f32, color: Hsla, height: f32) -> Div {
    let fraction = fraction.clamp(0.0, 1.0);
    div()
        .w_full()
        .h(px(height))
        .rounded(px(height / 2.0))
        .bg(theme::panel_alt())
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(relative(fraction))
                .rounded(px(height / 2.0))
                .bg(color),
        )
}
