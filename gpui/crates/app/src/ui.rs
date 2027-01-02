//! Small building blocks shared by the screens.

use containerui_core::hub::EngineStatus;
use containerui_core::model::{Container, ContainerState, Key};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::state::AppState;
use crate::theme::Palette;

pub fn icon(name: impl Into<Icon>) -> Icon {
    name.into()
}

/// One of the app's own icons, by its path in [`crate::assets`].
pub fn svg_icon(path: &'static str) -> Icon {
    Icon::empty().path(path)
}

// ---- Dots ----

pub fn dot(color: Hsla) -> Div {
    div().flex_none().size(px(9.)).rounded_full().bg(color)
}

/// The dot of something that is off: only its outline.
pub fn ring() -> Div {
    div().flex_none().size(px(9.)).rounded_full().border_1().border_color(Palette::muted())
}

pub fn container_dot(c: &Container) -> Div {
    match c.state {
        ContainerState::Running => dot(Palette::green()),
        ContainerState::Paused | ContainerState::Restarting | ContainerState::Removing => dot(Palette::yellow()),
        _ if c.failed() => dot(Palette::red()),
        _ => ring(),
    }
}

pub fn engine_dot(status: &EngineStatus) -> Div {
    match status {
        EngineStatus::Running => dot(Palette::green()),
        EngineStatus::Starting | EngineStatus::Restarting => dot(Palette::yellow()),
        EngineStatus::Error(_) => dot(Palette::red()),
        EngineStatus::Connecting | EngineStatus::Stopped(_) => ring(),
    }
}

// ---- Pages ----

/// The scrolling body of a page.
pub fn page(id: &'static str) -> Stateful<Div> {
    v_flex().id(id).size_full().overflow_y_scroll().bg(Palette::editor()).px(px(32.)).pt(px(26.)).pb(px(32.))
}

/// The name at the top of a page.
pub fn title(text: impl Into<SharedString>) -> Div {
    div().text_size(px(22.)).line_height(px(30.)).font_weight(FontWeight::SEMIBOLD).truncate().child(text.into())
}

/// The link above a title that leads back to the list.
pub fn back_link(label: &'static str) -> Stateful<Div> {
    h_flex()
        .id("back")
        .role(Role::Link)
        .aria_label(label)
        .flex_none()
        .self_start()
        .gap(px(4.))
        .pb(px(12.))
        .text_color(Palette::muted())
        .cursor_pointer()
        .hover(|s| s.text_color(Palette::text()))
        .child(icon(IconName::ChevronLeft).small())
        .child(label)
}

/// A quiet heading above a group of rows.
pub fn group_title(text: impl IntoElement) -> Div {
    h_flex().flex_none().h(px(34.)).items_end().pb(px(6.)).border_b_1().border_color(Palette::divider()).text_size(px(13.)).text_color(Palette::muted()).child(text)
}

/// A heading between the parts of a page.
pub fn section(title: impl Into<SharedString>) -> Div {
    div().flex_none().pt(px(22.)).pb(px(8.)).text_size(px(13.)).text_color(Palette::muted()).child(title.into())
}

/// A centred message for empty lists and things that can't be shown.
pub fn empty(title: impl Into<SharedString>, detail: Option<SharedString>) -> Div {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .child(div().font_weight(FontWeight::SEMIBOLD).child(title.into()))
        .when_some(detail, |d, text| d.child(div().max_w(px(480.)).text_center().text_color(Palette::muted()).child(text)))
}

// ---- Text ----

pub fn mono(text: impl Into<SharedString>, cx: &App) -> Div {
    div().font_family(cx.theme().mono_font_family.clone()).text_size(px(13.)).child(text.into())
}

pub fn muted(text: impl Into<SharedString>) -> Div {
    div().text_color(Palette::muted()).child(text.into())
}

/// A small explanation under something.
pub fn hint(text: impl IntoElement) -> Div {
    div().text_size(px(13.)).line_height(px(18.)).text_color(Palette::muted()).child(text)
}

/// A label/value grid, like an image's details.
pub fn details(rows: Vec<(&'static str, AnyElement)>, label_width: f32) -> Div {
    v_flex().flex_none().gap(px(10.)).children(rows.into_iter().map(move |(k, v)| {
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

/// A text that opens something.
pub fn link(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Stateful<Div> {
    let text = text.into();
    div().id(id).role(Role::Link).aria_label(text.clone()).text_color(Palette::accent()).cursor_pointer().hover(|s| s.underline()).child(text)
}

/// A line that shows or hides what is under it.
pub fn disclosure(id: &'static str, label: &'static str, open: bool) -> Stateful<Div> {
    h_flex()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .aria_expanded(open)
        .self_start()
        .gap(px(6.))
        .text_color(Palette::muted())
        .cursor_pointer()
        .hover(|s| s.text_color(Palette::text()))
        .child(icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }).small())
        .child(label)
}

// ---- Controls ----

/// A square icon-only button with a tooltip.
pub fn icon_button(id: impl Into<ElementId>, name: IconName, tooltip: &'static str) -> Button {
    Button::new(id).ghost().small().icon(icon(name)).tooltip(tooltip).accessibility_label(tooltip)
}

/// Side-by-side boxes to pick one from, with the picked one outlined.
pub fn choice<T: Clone + PartialEq + 'static>(
    id: &'static str,
    options: impl IntoIterator<Item = (T, SharedString)>,
    current: &T,
    fill: bool,
    on_pick: impl Fn(T, &mut Window, &mut App) + 'static,
) -> Div {
    let on_pick = std::rc::Rc::new(on_pick);
    h_flex().gap(px(if fill { 8. } else { 6. })).children(options.into_iter().enumerate().map(|(ix, (value, label))| {
        let on = value == *current;
        let pick = on_pick.clone();
        div()
            .id((id, ix))
            .role(Role::RadioButton)
            .aria_label(label.clone())
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .h(px(if fill { 34. } else { 30. }))
            .px(px(14.))
            .when(fill, |d| d.flex_1().min_w_0())
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.))
            .border_1()
            .cursor_pointer()
            .when(on, |d| d.bg(Palette::selected()).border_color(Palette::text()))
            .when(!on, |d| d.border_color(Palette::border()).hover(|s| s.bg(Palette::hover())))
            .child(div().truncate().child(label))
            .on_click(move |_, window, cx| pick(value.clone(), window, cx))
    }))
}

/// In a dialog that makes something, the engine to make it on. Shows nothing when only one is running.
pub fn engine_choice(state: &Entity<AppState>, engine: &Entity<String>, cx: &App) -> Option<Div> {
    let s = state.read(cx);
    let running: Vec<(String, SharedString)> = s.usable_engines().into_iter().filter(|e| s.is_running(&e.id)).map(|e| (e.id, e.name.into())).collect();
    if running.len() < 2 {
        return None;
    }
    let pick = engine.clone();
    Some(choice("dialog-engine", running, engine.read(cx), true, move |id, _, cx| {
        pick.update(cx, |e, cx| {
            *e = id;
            cx.notify();
        })
    }))
}

/// A container on another page, such as one that uses an image: a dot, its name and a detail.
pub fn container_link(id: impl Into<ElementId>, c: Option<&Container>, name: impl Into<SharedString>, detail: impl Into<SharedString>) -> Stateful<Div> {
    let name = name.into();
    h_flex()
        .id(id)
        .role(Role::Link)
        .aria_label(name.clone())
        .flex_none()
        .h(px(38.))
        .gap(px(12.))
        .border_b_1()
        .border_color(Palette::divider())
        .cursor_pointer()
        .hover(|s| s.bg(Palette::hover()))
        .child(c.map(container_dot).unwrap_or_else(ring))
        .child(div().flex_1().min_w_0().truncate().child(name))
        .child(muted(detail))
}

/// An ID for an element that stands for a thing on an engine.
pub fn key_id(prefix: &str, key: &Key) -> SharedString {
    format!("{prefix}-{}-{}", key.engine, key.id).into()
}

/// The engine a dialog starts with: the one shown, or the usual one. Says so when none is running.
pub fn dialog_engine(state: &Entity<AppState>, shown: Option<String>, cx: &mut App) -> Option<Entity<String>> {
    let s = state.read(cx);
    let usual = s.settings.engine_for_new().map(|e| e.id.clone());
    let running: Vec<String> = s.usable_engines().into_iter().map(|e| e.id).filter(|id| s.is_running(id)).collect();
    let pick = [shown, usual].into_iter().flatten().find(|id| running.contains(id)).or_else(|| running.first().cloned());
    if pick.is_none() {
        state.update(cx, |s, cx| s.notify(crate::state::Tone::Warning, "Start an engine first.".into(), cx));
    }
    pick.map(|id| cx.new(|_| id))
}

/// In place of something that isn't there any more, or whose engine isn't running.
pub fn gone(s: &AppState, engine: &str, name: &str) -> Div {
    let on = s.engine_name(engine);
    if !s.is_running(engine) {
        empty(format!("{on} isn't running"), Some(format!("{name} shows again once it's started.").into()))
    } else if s.engine(engine).loaded {
        empty(format!("{name} was deleted"), Some(format!("It's no longer on {on}.").into()))
    } else {
        empty("Loading…", None)
    }
}

/// A name and its value, such as a variable or a label.
pub fn pair(name: String, value: String, cx: &App) -> Div {
    h_flex()
        .flex_none()
        .items_start()
        .gap(px(16.))
        .py(px(5.))
        .border_b_1()
        .border_color(Palette::divider())
        .child(mono(name, cx).w(px(300.)).flex_none().truncate().text_color(Palette::muted()))
        .child(mono(value, cx).flex_1().min_w_0())
}
