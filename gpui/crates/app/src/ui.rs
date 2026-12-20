//! Small building blocks shared by the screens.

use containerui_core::model::ContainerState;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::Palette;

pub fn icon(name: IconName) -> Icon {
    Icon::new(name)
}

pub fn state_color(state: ContainerState) -> Hsla {
    match state {
        ContainerState::Running => Palette::green(),
        ContainerState::Exited | ContainerState::Dead => Palette::red(),
        ContainerState::Paused | ContainerState::Restarting | ContainerState::Removing => Palette::yellow(),
        _ => Palette::faint(),
    }
}

pub fn dot(color: Hsla, size: f32) -> Div {
    div().flex_none().size(px(size)).rounded_full().bg(color)
}

/// The coloured status label, such as "Running" or "Exited (255)".
pub fn chip(label: impl Into<SharedString>, state: ContainerState) -> Div {
    let (bg, fg) = match state {
        ContainerState::Running => (Palette::green_bg(), Palette::green()),
        ContainerState::Exited | ContainerState::Dead => (Palette::red_bg(), Palette::red_text()),
        ContainerState::Paused | ContainerState::Restarting | ContainerState::Removing => (Palette::yellow_bg(), Palette::yellow()),
        _ => (Palette::grey_bg(), Palette::text2()),
    };
    tag(label, bg, fg)
}

pub fn tag(label: impl Into<SharedString>, bg: Hsla, fg: Hsla) -> Div {
    div().flex_none().px(px(8.)).py(px(1.)).rounded(px(3.)).text_size(px(12.)).bg(bg).text_color(fg).child(label.into())
}

/// A square icon-only button with a tooltip.
pub fn icon_button(id: impl Into<ElementId>, name: IconName, tooltip: &'static str) -> Button {
    Button::new(id).ghost().small().icon(icon(name)).tooltip(tooltip).accessibility_label(tooltip)
}

/// A small upper-case heading, like "CONTAINERS" in the explorer.
pub fn caps(text: impl Into<SharedString>) -> Div {
    div().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(Palette::muted()).child(text.into())
}

pub fn mono(text: impl Into<SharedString>, cx: &App) -> Div {
    div().font_family(cx.theme().mono_font_family.clone()).text_size(px(12.)).child(text.into())
}

pub fn muted(text: impl Into<SharedString>) -> Div {
    div().text_color(Palette::muted()).child(text.into())
}

/// A label/value grid, like the image and file details.
pub fn details(rows: Vec<(&'static str, AnyElement)>, label_width: f32) -> Div {
    v_flex().gap(px(10.)).children(rows.into_iter().map(move |(k, v)| {
        h_flex()
            .items_start()
            .gap(px(12.))
            .child(div().flex_none().w(px(label_width)).text_color(Palette::muted()).child(k))
            .child(div().flex_1().min_w_0().child(v))
    }))
}

pub fn text_value(v: impl Into<SharedString>) -> AnyElement {
    div().child(v.into()).into_any_element()
}

pub fn mono_value(v: impl Into<SharedString>, cx: &App) -> AnyElement {
    mono(v, cx).into_any_element()
}

/// A centred message for empty lists and unreachable engines.
pub fn empty(title: impl Into<SharedString>, detail: Option<SharedString>) -> Div {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(title.into()))
        .when_some(detail, |d, text| d.child(div().max_w(px(480.)).text_center().text_color(Palette::muted()).child(text)))
}

/// A one-line header above a list: title, a summary under it, and controls on the right.
pub fn page_header(title: impl Into<SharedString>, summary: impl Into<SharedString>) -> Div {
    h_flex()
        .px(px(20.))
        .pt(px(14.))
        .pb(px(12.))
        .gap(px(12.))
        .items_end()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(title.into()))
                .child(div().mt(px(4.)).text_color(Palette::muted()).child(summary.into())),
        )
}

/// A segmented All / Running / Stopped style filter.
pub fn segmented<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &[(T, &'static str)],
    current: T,
    on_pick: impl Fn(T, &mut Window, &mut App) + 'static,
) -> Div {
    let on_pick = std::rc::Rc::new(on_pick);
    h_flex().p(px(3.)).gap(px(2.)).rounded(px(4.)).border_1().border_color(Palette::divider()).children(options.iter().enumerate().map(
        |(ix, (value, label))| {
            let value = *value;
            let on = value == current;
            let pick = on_pick.clone();
            div()
                .id((id, ix))
                .h(px(26.))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded(px(4.))
                .cursor_pointer()
                .font_weight(FontWeight::MEDIUM)
                .when(on, |d| d.bg(Palette::selected()).text_color(Palette::text()))
                .when(!on, |d| d.text_color(Palette::muted()).hover(|s| s.bg(Palette::hover())))
                .child(*label)
                .on_click(move |_, window, cx| pick(value, window, cx))
        },
    ))
}

/// A table cell's content, centred vertically in the row.
pub fn cell(content: AnyElement) -> Div {
    h_flex().size_full().items_center().child(content)
}
