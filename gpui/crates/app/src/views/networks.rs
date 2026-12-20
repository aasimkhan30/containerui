//! Networks: the explorer's menu for one, the create dialog, and the page a network opens in.

use containerui_core::api;
use containerui_core::model::Network;
use containerui_core::util::short_time;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogButtonProps;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::confirm::confirm;
use crate::nav::Nav;
use crate::state::AppState;
use crate::theme::Palette;
use crate::ui;

/// The actions for one network, shown on its explorer row. Docker's own networks can't be deleted.
pub fn menu(state: Entity<AppState>, network: Network, menu: PopupMenu) -> PopupMenu {
    let id = network.id.clone();
    menu.item(PopupMenuItem::new("Copy network ID").icon(ui::icon(IconName::Copy)).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(id.clone()))))
        .separator()
        .item(PopupMenuItem::new("Delete").icon(ui::icon(IconName::Trash)).danger().disabled(network.is_built_in()).on_click(move |_, w, cx| delete(&state, &network, w, cx)))
}

fn delete(state: &Entity<AppState>, n: &Network, window: &mut Window, cx: &mut App) {
    let s = state.clone();
    let (id, name) = (n.id.clone(), n.name.clone());
    confirm(state, format!("Delete {name}?"), "Containers must be disconnected from it first.", "Delete", window, cx, move |_, cx| {
        let (id, name) = (id.clone(), name.clone());
        s.update(cx, |s, cx| {
            s.perform(format!("network:{id}"), format!("Deleting {name}"), format!("Couldn't delete {name}"), move |d| async move {
                api::remove_network(&d, &id).await?;
                Ok(Some(format!("Deleted {name}.")))
            }, cx)
        });
    });
}

/// Asks for a name, and optionally a subnet and gateway, and creates a bridge network.
pub fn open_create(state: &Entity<AppState>, window: &mut Window, cx: &mut App) {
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
        dialog
            .title("Create a network")
            .w(px(460.))
            .child(
                v_flex()
                    .gap(px(8.))
                    .child(Input::new(&name))
                    .child(Input::new(&subnet))
                    .child(Input::new(&gateway))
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
                st.update(cx, |s, cx| {
                    let n = name.clone();
                    s.perform("create-network", format!("Creating {name}"), format!("Couldn't create {name}"), move |d| async move {
                        api::create_network(&d, &n, "bridge", &subnet, &gateway, internal).await?;
                        Ok(Some(format!("Created {n}.")))
                    }, cx)
                });
                true
            })
    });
    focus.update(cx, |i, cx| i.focus(window, cx));
}

/// The tab a network opens in: its addresses and the containers connected to it.
pub struct NetworkPage {
    state: Entity<AppState>,
    id: String,
    /// The network's name when the page opened, for the tab once the network is gone.
    name: String,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Nav> for NetworkPage {}

impl NetworkPage {
    pub fn new(state: Entity<AppState>, id: String, cx: &mut Context<Self>) -> Self {
        let name = state.read(cx).networks.iter().find(|n| n.id == id).map(|n| n.name.clone()).unwrap_or_else(|| id.chars().take(12).collect());
        let subs = vec![cx.observe(&state, |_, _, cx| cx.notify())];
        Self { state, id, name, _subs: subs }
    }

    pub fn name(&self) -> String {
        self.name.clone()
    }
}

impl Render for NetworkPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let Some(n) = s.networks.iter().find(|n| n.id == self.id).cloned() else {
            return ui::empty("This network was deleted", Some(format!("{} is no longer on this engine.", self.name).into())).into_any_element();
        };
        let state = self.state.clone();
        let id = n.id.clone();
        let members: Vec<_> = n.members.iter().map(|m| (m.clone(), s.containers.iter().find(|c| c.id == m.id).cloned())).collect();
        let n2 = n.clone();
        ui::detail_page("network-page")
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(ui::detail_title(n.name.clone()))
                    .when(n.is_built_in(), |d| d.child(ui::tag("built-in", Palette::grey_bg(), Palette::text2())))
                    .when(n.internal, |d| d.child(ui::tag("internal", Palette::grey_bg(), Palette::text2()))),
            )
            .child(ui::muted(format!("{} · {}", n.driver, n.scope)))
            .child(
                h_flex()
                    .gap(px(6.))
                    .pt(px(12.))
                    .child(Button::new("net-copy").outline().small().icon(ui::icon(IconName::Copy)).label("Copy ID").on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(id.clone()))
                    }))
                    .child(ui::icon_button("net-del", IconName::Trash, "Delete").disabled(n.is_built_in()).on_click(move |_, w, cx| delete(&state, &n2, w, cx))),
            )
            .child(ui::detail_section("DETAILS"))
            .child(ui::details(
                vec![
                    ("Network ID", ui::mono_value(n.short_id().to_string(), cx)),
                    ("Subnet", ui::mono_value(n.subnet.clone().unwrap_or_else(|| "—".into()), cx)),
                    ("Gateway", ui::mono_value(n.gateway.clone().unwrap_or_else(|| "—".into()), cx)),
                    ("Internal", ui::text_value(if n.internal { "Yes" } else { "No" })),
                    ("Created", ui::text_value(n.created.map(short_time).unwrap_or_else(|| "—".into()))),
                ],
                110.,
            ))
            .child(ui::detail_section("CONTAINERS"))
            .when(members.is_empty(), |d| d.child(ui::muted("No containers are connected.")))
            .children(members.into_iter().map(|(m, c)| {
                let id = m.id.clone();
                h_flex()
                    .id(SharedString::from(format!("member-{}", m.id)))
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
                    .child(ui::dot(c.as_ref().map(|c| ui::state_color(c.state)).unwrap_or(Palette::faint()), 8.))
                    .child(div().flex_1().truncate().child(m.name.clone()))
                    .child(ui::mono(m.ipv4.clone().unwrap_or_default(), cx).text_color(Palette::muted()))
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Nav::OpenContainer(id.clone(), None))))
            }))
            .into_any_element()
    }
}
