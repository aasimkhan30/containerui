//! Networks: the menu for one, the create dialog, and the page a network opens in.

use containerui_core::api;
use containerui_core::model::{Key, Network};
use containerui_core::util::short_time;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::checkbox::Checkbox;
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

/// The actions for one network. The engine's own networks can't be deleted.
pub fn menu(state: Entity<AppState>, network: Network, menu: PopupMenu) -> PopupMenu {
    let id = network.id.clone();
    menu.item(PopupMenuItem::new("Copy ID").icon(ui::icon(IconName::Copy)).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(id.clone()))))
        .separator()
        .item(PopupMenuItem::new("Delete").icon(ui::icon(IconName::Trash)).danger().disabled(network.is_built_in()).on_click(move |_, w, cx| delete(&state, &network, w, cx)))
}

fn delete(state: &Entity<AppState>, n: &Network, window: &mut Window, cx: &mut App) {
    let s = state.clone();
    let (key, name) = (n.key(), n.name.clone());
    confirm(state, format!("Delete {name}?"), "Containers must be disconnected from it first.", "Delete", window, cx, move |_, cx| {
        let (key, name) = (key.clone(), name.clone());
        s.update(cx, |s, cx| {
            let id = key.id.clone();
            s.perform(key, format!("Deleting {name}"), format!("Couldn't delete {name}"), move |d| async move {
                api::remove_network(&d, &id).await?;
                Ok(Some(format!("{name} deleted.")))
            }, cx)
        });
    });
}

/// Asks for a name, and optionally a subnet and gateway, and creates a bridge network.
pub fn open_create(state: &Entity<AppState>, engine: Option<String>, window: &mut Window, cx: &mut App) {
    let Some(engine) = ui::dialog_engine(state, engine, cx) else { return };
    let name = cx.new(|cx| InputState::new(window, cx).placeholder("Name"));
    let subnet = cx.new(|cx| InputState::new(window, cx).placeholder("Subnet, such as 172.30.0.0/16 (optional)"));
    let gateway = cx.new(|cx| InputState::new(window, cx).placeholder("Gateway (optional)"));
    let internal = cx.new(|_| false);
    let state = state.clone();
    let focus = name.clone();
    window.open_dialog(cx, move |dialog, _, cx| {
        let (n, s, g, st, int) = (name.clone(), subnet.clone(), gateway.clone(), state.clone(), internal.clone());
        let checked = *internal.read(cx);
        let int2 = internal.clone();
        let engine = engine.clone();
        dialog
            .title("Create a network")
            .w(px(460.))
            .child(
                v_flex()
                    .gap(px(12.))
                    .child(Input::new(&name).aria_label("Name"))
                    .children(ui::engine_choice(&state, &engine, cx))
                    .child(Input::new(&subnet).aria_label("Subnet"))
                    .child(Input::new(&gateway).aria_label("Gateway"))
                    .child(Checkbox::new("internal").label("Internal: no access to the outside world").checked(checked).on_click(move |v, _, cx| {
                        int2.update(cx, |x, cx| {
                            *x = *v;
                            cx.notify();
                        })
                    })),
            )
            .button_props(DialogButtonProps::default().ok_text("Create").show_cancel(true))
            .on_ok(move |_, _, cx| {
                let name = n.read(cx).value().trim().to_string();
                if name.is_empty() {
                    return false;
                }
                let subnet = s.read(cx).value().trim().to_string();
                let gateway = g.read(cx).value().trim().to_string();
                let internal = *int.read(cx);
                let key = Key::new(engine.read(cx).clone(), format!("new:{name}"));
                st.update(cx, |s, cx| {
                    let n = name.clone();
                    s.perform(key, format!("Creating {name}"), format!("Couldn't create {name}"), move |d| async move {
                        api::create_network(&d, &n, "bridge", &subnet, &gateway, internal).await?;
                        Ok(Some(format!("{n} created.")))
                    }, cx)
                });
                true
            })
    });
    focus.update(cx, |i, cx| i.focus(window, cx));
}

/// The page a network opens in: its addresses and the containers connected to it.
pub struct NetworkPage {
    state: Entity<AppState>,
    key: Key,
    /// The network's name when the page opened, for when the network is gone.
    name: String,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Nav> for NetworkPage {}

impl NetworkPage {
    pub fn new(state: Entity<AppState>, key: Key, cx: &mut Context<Self>) -> Self {
        let name = state.read(cx).networks.iter().find(|n| n.key() == key).map(|n| n.name.clone()).unwrap_or_else(|| key.id.chars().take(12).collect());
        let subs = vec![cx.observe(&state, |_, _, cx| cx.notify())];
        Self { state, key, name, _subs: subs }
    }
}

impl Render for NetworkPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let back = ui::back_link(Section::Networks.label()).on_click(cx.listener(|_, _, _, cx| cx.emit(Nav::List(Section::Networks))));
        let s = self.state.read(cx);
        let Some(n) = s.networks.iter().find(|n| n.key() == self.key).cloned() else {
            return ui::page("network-page").child(back).child(ui::gone(s, &self.key.engine, &self.name)).into_any_element();
        };
        let members: Vec<_> = n.members.iter().map(|m| (m.clone(), s.container(&Key::new(&n.engine, &m.id)).cloned())).collect();
        let about = {
            let mut text = format!("{} network on {}", n.driver, s.engine_name(&n.engine));
            if n.is_built_in() {
                text.push_str(", built in");
            }
            if n.internal {
                text.push_str(", with no access to the outside world");
            }
            text
        };
        let mut rows = vec![("ID", ui::mono_value(n.short_id().to_string(), cx))];
        if let Some(subnet) = &n.subnet {
            rows.push(("Subnet", ui::mono_value(subnet.clone(), cx)));
        }
        if let Some(gateway) = &n.gateway {
            rows.push(("Gateway", ui::mono_value(gateway.clone(), cx)));
        }
        rows.push(("Scope", ui::text_value(n.scope.clone())));
        if let Some(t) = n.created {
            rows.push(("Made", ui::text_value(short_time(t))));
        }
        let (state, n2) = (self.state.clone(), n.clone());
        ui::page("network-page")
            .child(back)
            .child(
                h_flex()
                    .flex_none()
                    .gap(px(8.))
                    .child(v_flex().flex_1().min_w_0().gap(px(2.)).child(ui::title(n.name.clone())).child(ui::muted(about)))
                    .when(!n.is_built_in(), |d| d.child(Button::new("net-del").outline().label("Delete").on_click(move |_, w, cx| delete(&state, &n2, w, cx)))),
            )
            .child(div().flex_none().pt(px(24.)).child(ui::details(rows, 110.)))
            .child(ui::section("Connected containers"))
            .when(members.is_empty(), |d| d.child(ui::muted("None.")))
            .children(members.into_iter().map(|(m, c)| {
                let key = Key::new(&n.engine, &m.id);
                ui::container_link(ui::key_id("member", &key), c.as_ref(), m.name.clone(), m.ipv4.clone().unwrap_or_default())
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Nav::OpenContainer(key.clone(), None))))
            }))
            .into_any_element()
    }
}
