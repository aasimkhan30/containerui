//! Small building blocks shared by the screens.

use containerui_core::model::{Container, ContainerState};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Size, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::Palette;

pub fn icon(name: impl Into<Icon>) -> Icon {
    name.into()
}

/// One of the app's own icons, by its path in [`crate::assets`].
pub fn svg_icon(path: &'static str) -> Icon {
    Icon::empty().path(path)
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

/// An icon button for a panel header, sized like VS Code's view actions.
pub fn header_button(id: impl Into<ElementId>, name: IconName, tooltip: &'static str) -> Button {
    // A button sized in pixels draws its icon at three quarters of that: 22 px gives VS Code's 16 px icons.
    Button::new(id).ghost().with_size(Size::Size(px(22.))).icon(icon(name)).tooltip(tooltip).accessibility_label(tooltip)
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

/// The scrolling body of an image, volume or network tab.
pub fn detail_page(id: &'static str) -> Stateful<Div> {
    v_flex().id(id).size_full().overflow_y_scroll().bg(Palette::editor()).px(px(20.)).py(px(16.)).gap(px(4.))
}

/// The name at the top of a [`detail_page`].
pub fn detail_title(text: impl Into<SharedString>) -> Div {
    div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child(text.into())
}

/// A heading between the parts of a [`detail_page`].
pub fn detail_section(title: &'static str) -> Div {
    div().pt(px(18.)).pb(px(8.)).child(caps(title))
}

/// A container on a detail page, such as one that uses an image: a dot, its name and its state.
pub fn container_link(id: SharedString, c: &Container) -> Stateful<Div> {
    h_flex()
        .id(id)
        .max_w(px(640.))
        .gap(px(8.))
        .px(px(10.))
        .py(px(6.))
        .mb(px(4.))
        .rounded(px(4.))
        .border_1()
        .border_color(Palette::divider())
        .cursor_pointer()
        .hover(|s| s.bg(Palette::hover()))
        .child(dot(state_color(c.state), 8.))
        .child(div().flex_1().truncate().child(c.name.clone()))
        .child(chip(c.state_label(), c.state))
}

/// A segmented All / Running / Stopped style filter.
pub fn segmented<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &[(T, &'static str)],
    current: T,
    on_pick: impl Fn(T, &mut Window, &mut App) + 'static,
) -> Div {
    segmented_with(id, options, current, on_pick, false)
}

/// A smaller [`segmented`] that fills its width, for a side panel.
pub fn segmented_fill<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &[(T, &'static str)],
    current: T,
    on_pick: impl Fn(T, &mut Window, &mut App) + 'static,
) -> Div {
    segmented_with(id, options, current, on_pick, true).w_full()
}

fn segmented_with<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &[(T, &'static str)],
    current: T,
    on_pick: impl Fn(T, &mut Window, &mut App) + 'static,
    fill: bool,
) -> Div {
    let on_pick = std::rc::Rc::new(on_pick);
    h_flex().p(px(if fill { 2. } else { 3. })).gap(px(2.)).rounded(px(4.)).border_1().border_color(Palette::divider()).children(options.iter().enumerate().map(
        |(ix, (value, label))| {
            let value = *value;
            let on = value == current;
            let pick = on_pick.clone();
            div()
                .id((id, ix))
                .h(px(if fill { 24. } else { 26. }))
                .px(px(if fill { 6. } else { 12. }))
                .when(fill, |d| d.flex_1().justify_center().text_size(px(13.)))
                .flex()
                .items_center()
                .rounded(px(4.))
                .cursor_pointer()
                .font_weight(FontWeight::MEDIUM)
                // The same neutral fill as the rail's open section, which reads in light and dark alike.
                .when(on, |d| d.bg(Palette::text().opacity(0.12)).text_color(Palette::text()))
                .when(!on, |d| d.text_color(Palette::muted()).hover(|s| s.bg(Palette::hover())))
                .child(*label)
                .on_click(move |_, window, cx| pick(value, window, cx))
        },
    ))
}
