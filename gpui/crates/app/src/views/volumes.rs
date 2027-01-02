//! Volumes: the menu for one, the create dialog, and the page a volume opens in.

use containerui_core::api;
use containerui_core::model::{Container, Key, Volume};
use containerui_core::util::{format_size, short_time};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::dialog::DialogButtonProps;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::confirm::confirm;
use crate::nav::{Nav, Section};
use crate::state::AppState;
use crate::ui;

/// Containers that mount a volume, on the engine it's on.
pub fn users<'a>(containers: &'a [Container], volume: &Key) -> Vec<&'a Container> {
    containers.iter().filter(|c| c.engine == volume.engine && c.volumes.contains(&volume.id)).collect()
}

fn cut(name: &str) -> String {
    name.chars().take(12).collect()
}

/// What to call a volume: its name, cut to 12 characters when the engine made it up.
pub fn label(v: &Volume) -> String {
    if v.is_anonymous() { cut(&v.name) } else { v.name.clone() }
}

/// The actions for one volume.
pub fn menu(state: Entity<AppState>, key: Key, menu: PopupMenu) -> PopupMenu {
    let copy = key.id.clone();
    menu.item(PopupMenuItem::new("Copy name").icon(ui::icon(IconName::Copy)).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))))
        .separator()
        .item(PopupMenuItem::new("Delete").icon(ui::icon(IconName::Trash)).danger().on_click(move |_, w, cx| delete(&state, key.clone(), w, cx)))
}

fn delete(state: &Entity<AppState>, key: Key, window: &mut Window, cx: &mut App) {
    let s = state.clone();
    // An engine-made name is 64 characters long.
    let name = if key.id.len() == 64 { cut(&key.id) } else { key.id.clone() };
    confirm(state, format!("Delete {name}?"), "Everything stored in it is lost.", "Delete", window, cx, move |_, cx| {
        let (key, n) = (key.clone(), name.clone());
        s.update(cx, |s, cx| {
            let id = key.id.clone();
            s.perform(key, format!("Deleting {n}"), format!("Couldn't delete {n}"), move |d| async move {
                api::remove_volume(&d, &id).await?;
                Ok(Some(format!("{n} deleted.")))
            }, cx)
        });
    });
}

/// Asks for a name, and for the engine when several are running, and creates a volume.
pub fn open_create(state: &Entity<AppState>, engine: Option<String>, window: &mut Window, cx: &mut App) {
    let Some(engine) = ui::dialog_engine(state, engine, cx) else { return };
    let input = cx.new(|cx| InputState::new(window, cx).placeholder("Name"));
    let state = state.clone();
    let focus = input.clone();
    window.open_dialog(cx, move |dialog, _, cx| {
        let (input, state, engine) = (input.clone(), state.clone(), engine.clone());
        dialog
            .title("Create a volume")
            .w(px(460.))
            .child(v_flex().gap(px(12.)).child(Input::new(&input).aria_label("Name")).children(ui::engine_choice(&state, &engine, cx)))
            .button_props(DialogButtonProps::default().ok_text("Create").show_cancel(true))
            .on_ok(move |_, _, cx| {
                let name = input.read(cx).value().trim().to_string();
                if name.is_empty() {
                    return false;
                }
                let key = Key::new(engine.read(cx).clone(), format!("new:{name}"));
                state.update(cx, |s, cx| {
                    let n = name.clone();
                    s.perform(key, format!("Creating {name}"), format!("Couldn't create {name}"), move |d| async move {
                        api::create_volume(&d, &n).await?;
                        Ok(Some(format!("{n} created.")))
                    }, cx)
                });
                true
            })
    });
    focus.update(cx, |i, cx| i.focus(window, cx));
}

/// The page a volume opens in: where it lives, which containers mount it, and its labels.
pub struct VolumePage {
    state: Entity<AppState>,
    key: Key,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Nav> for VolumePage {}

impl VolumePage {
    pub fn new(state: Entity<AppState>, key: Key, cx: &mut Context<Self>) -> Self {
        let subs = vec![cx.observe(&state, |_, _, cx| cx.notify())];
        Self { state, key, _subs: subs }
    }
}

impl Render for VolumePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let back = ui::back_link(Section::Volumes.label()).on_click(cx.listener(|_, _, _, cx| cx.emit(Nav::List(Section::Volumes))));
        let s = self.state.read(cx);
        let Some(v) = s.volumes.iter().find(|v| v.key() == self.key).cloned() else {
            return ui::page("volume-page").child(back).child(ui::gone(s, &self.key.engine, &self.key.id)).into_any_element();
        };
        let users: Vec<Container> = users(&s.containers, &self.key).into_iter().cloned().collect();
        let about = match v.size {
            Some(size) => format!("{}, on {}", format_size(size), s.engine_name(&v.engine)),
            None => format!("On {}", s.engine_name(&v.engine)),
        };
        let (state, key) = (self.state.clone(), self.key.clone());
        let mut labels: Vec<_> = v.labels.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        labels.sort();
        let mut rows = vec![("Kept in", ui::mono_value(v.mountpoint.clone(), cx)), ("Driver", ui::text_value(v.driver.clone()))];
        if let Some(t) = v.created {
            rows.push(("Made", ui::text_value(short_time(t))));
        }
        ui::page("volume-page")
            .child(back)
            .child(
                h_flex()
                    .flex_none()
                    .gap(px(8.))
                    .child(v_flex().flex_1().min_w_0().gap(px(2.)).child(ui::title(label(&v))).child(ui::muted(about)))
                    .child(Button::new("vol-del").outline().label("Delete").on_click(move |_, w, cx| delete(&state, key.clone(), w, cx))),
            )
            .child(div().flex_none().pt(px(24.)).child(ui::details(rows, 110.)))
            .child(ui::section("Used by"))
            .when(users.is_empty(), |d| d.child(ui::muted("No containers.")))
            .children(users.into_iter().map(|c| {
                let key = c.key();
                ui::container_link(ui::key_id("user", &key), Some(&c), c.name.clone(), c.state_label())
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Nav::OpenContainer(key.clone(), None))))
            }))
            .when(!labels.is_empty(), |el| el.child(ui::section("Labels")).children(labels.into_iter().map(|(k, v)| ui::pair(k, v, cx))))
            .into_any_element()
    }
}
