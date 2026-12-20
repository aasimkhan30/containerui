//! Volumes: the explorer's menu for one, the create dialog, and the page a volume opens in.

use containerui_core::api;
use containerui_core::model::{Container, Volume};
use containerui_core::util::{format_size, short_time};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::dialog::DialogButtonProps;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::confirm::confirm;
use crate::nav::Nav;
use crate::state::AppState;
use crate::theme::Palette;
use crate::ui;

/// Containers that mount a volume, by volume name.
pub fn users<'a>(containers: &'a [Container], volume: &str) -> Vec<&'a Container> {
    containers.iter().filter(|c| c.volumes.iter().any(|v| v == volume)).collect()
}

/// What to call a volume: its name, cut to 12 characters when Docker made it up.
pub fn label(v: &Volume) -> String {
    if v.is_anonymous() { v.name.chars().take(12).collect() } else { v.name.clone() }
}

/// The actions for one volume, shown on its explorer row.
pub fn menu(state: Entity<AppState>, name: String, menu: PopupMenu) -> PopupMenu {
    let copy = name.clone();
    menu.item(PopupMenuItem::new("Copy name").icon(ui::icon(IconName::Copy)).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))))
        .separator()
        .item(PopupMenuItem::new("Delete").icon(ui::icon(IconName::Trash)).danger().on_click(move |_, w, cx| delete(&state, name.clone(), w, cx)))
}

fn delete(state: &Entity<AppState>, name: String, window: &mut Window, cx: &mut App) {
    let s = state.clone();
    confirm(state, format!("Delete {name}?"), "Everything stored in it is lost.", "Delete", window, cx, move |_, cx| {
        let n = name.clone();
        s.update(cx, |s, cx| {
            s.perform(format!("volume:{n}"), format!("Deleting {n}"), format!("Couldn't delete {n}"), move |d| async move {
                api::remove_volume(&d, &n).await?;
                Ok(Some(format!("Deleted {n}.")))
            }, cx)
        });
    });
}

/// Asks for a name and creates a volume.
pub fn open_create(state: &Entity<AppState>, window: &mut Window, cx: &mut App) {
    let input = cx.new(|cx| InputState::new(window, cx).placeholder("Name"));
    let state = state.clone();
    let focus = input.clone();
    window.open_dialog(cx, move |dialog, _, _| {
        let (input, state) = (input.clone(), state.clone());
        dialog
            .title("Create a volume")
            .w(px(420.))
            .child(Input::new(&input))
            .button_props(DialogButtonProps::default().ok_text("Create").show_cancel(true))
            .on_ok(move |_, _, cx| {
                let name = input.read(cx).value().trim().to_string();
                if name.is_empty() {
                    return false;
                }
                state.update(cx, |s, cx| {
                    let n = name.clone();
                    s.perform("create-volume", format!("Creating {name}"), format!("Couldn't create {name}"), move |d| async move {
                        api::create_volume(&d, &n).await?;
                        Ok(Some(format!("Created {n}.")))
                    }, cx)
                });
                true
            })
    });
    focus.update(cx, |i, cx| i.focus(window, cx));
}

/// The tab a volume opens in: where it lives, which containers mount it, and its labels.
pub struct VolumePage {
    state: Entity<AppState>,
    name: String,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Nav> for VolumePage {}

impl VolumePage {
    pub fn new(state: Entity<AppState>, name: String, cx: &mut Context<Self>) -> Self {
        let subs = vec![cx.observe(&state, |_, _, cx| cx.notify())];
        Self { state, name, _subs: subs }
    }
}

impl Render for VolumePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let Some(v) = s.volumes.iter().find(|v| v.name == self.name).cloned() else {
            return ui::empty("This volume was deleted", Some(format!("{} is no longer on this engine.", self.name).into())).into_any_element();
        };
        let users: Vec<Container> = users(&s.containers, &v.name).into_iter().cloned().collect();
        let state = self.state.clone();
        let (name, copy) = (v.name.clone(), v.name.clone());
        let mut labels: Vec<_> = v.labels.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        labels.sort();
        ui::detail_page("volume-page")
            .child(ui::detail_title(v.name.clone()))
            .child(ui::muted(format!("{} · {}", v.driver, v.size.map(format_size).unwrap_or_else(|| "size unknown".into()))))
            .child(
                h_flex()
                    .gap(px(6.))
                    .pt(px(12.))
                    .child(Button::new("vol-copy").outline().small().icon(ui::icon(IconName::Copy)).label("Copy name").on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                    }))
                    .child(ui::icon_button("vol-del", IconName::Trash, "Delete").on_click(move |_, w, cx| delete(&state, name.clone(), w, cx))),
            )
            .child(ui::detail_section("DETAILS"))
            .child(ui::details(
                vec![
                    ("Mount point", ui::mono_value(v.mountpoint.clone(), cx)),
                    ("Driver", ui::text_value(v.driver.clone())),
                    ("Created", ui::text_value(v.created.map(short_time).unwrap_or_else(|| "—".into()))),
                ],
                110.,
            ))
            .child(ui::detail_section("USED BY"))
            .when(users.is_empty(), |d| d.child(ui::muted("No containers use this volume.")))
            .children(users.into_iter().map(|c| {
                let id = c.id.clone();
                ui::container_link(SharedString::from(format!("vuser-{}", c.id)), &c).on_click(cx.listener(move |_, _, _, cx| cx.emit(Nav::OpenContainer(id.clone(), None))))
            }))
            .when(!labels.is_empty(), |el| {
                el.child(ui::detail_section("LABELS")).children(labels.into_iter().map(|(k, v)| {
                    v_flex().py(px(3.)).child(ui::mono(k, cx).text_color(Palette::muted())).child(ui::mono(v, cx).text_color(Palette::text2()))
                }))
            })
            .into_any_element()
    }
}
