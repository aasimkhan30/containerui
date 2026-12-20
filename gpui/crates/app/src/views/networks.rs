//! Networks: the list, and details for the selected one.

use containerui_core::api;
use containerui_core::model::Network;
use containerui_core::util::{relative_time, short_time};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogButtonProps;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableEvent, TableState};
use gpui_kit::component::{Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::confirm::confirm;
use crate::nav::Nav;
use crate::state::AppState;
use crate::theme::Palette;
use crate::ui;

pub struct Rows {
    rows: Vec<Network>,
    state: Entity<AppState>,
}

impl Rows {
    fn rebuild(&mut self, cx: &App) {
        let mut rows = self.state.read(cx).networks.clone();
        rows.sort_by(|a, b| a.is_built_in().cmp(&b.is_built_in()).then(a.name.cmp(&b.name)));
        self.rows = rows;
    }
}

fn delete(state: &Entity<AppState>, n: &Network, window: &mut Window, cx: &mut App) {
    let s = state.clone();
    let (id, name) = (n.id.clone(), n.name.clone());
    confirm(state, format!("Delete {name}?"), "Containers must be disconnected from it first.", "Delete", window, cx, move |_, cx| {
        let (id, name) = (id.clone(), name.clone());
        s.update(cx, |s, cx| {
            s.perform(format!("network:{id}"), format!("Couldn't delete {name}"), move |d| async move {
                api::remove_network(&d, &id).await?;
                Ok(Some(format!("Deleted {name}.")))
            }, cx)
        });
    });
}

impl TableDelegate for Rows {
    fn columns_count(&self, _: &App) -> usize {
        5
    }
    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }
    fn column(&self, col: usize, _: &App) -> Column {
        match col {
            0 => Column::new("name", "Name").width(px(300.)).min_width(px(160.)),
            1 => Column::new("driver", "Driver").width(px(90.)),
            2 => Column::new("subnet", "Subnet").width(px(160.)),
            3 => Column::new("containers", "Containers").width(px(100.)).text_right(),
            _ => Column::new("created", "Created").width(px(130.)),
        }
    }
    fn cell_label(&self, row: usize, col: usize, _: &App) -> Option<SharedString> {
        let n = self.rows.get(row)?;
        Some(match col {
            0 => n.name.clone().into(),
            1 => n.driver.clone().into(),
            2 => n.subnet.clone().unwrap_or_default().into(),
            3 => n.members.len().to_string().into(),
            _ => n.created.map(relative_time).unwrap_or_default().into(),
        })
    }
    fn context_menu(&mut self, row: usize, menu: PopupMenu, _: &mut Window, _: &mut Context<TableState<Self>>) -> PopupMenu {
        let Some(n) = self.rows.get(row).cloned() else { return menu };
        let state = self.state.clone();
        let id = n.id.clone();
        menu.item(PopupMenuItem::new("Copy network ID").icon(ui::icon(IconName::Copy)).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(id.clone()))))
            .separator()
            .item(PopupMenuItem::new("Delete").icon(ui::icon(IconName::Trash)).danger().disabled(n.is_built_in()).on_click(move |_, w, cx| delete(&state, &n, w, cx)))
    }
    fn render_td(&mut self, row: usize, col: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let el: AnyElement = (|| -> AnyElement {
        let Some(n) = self.rows.get(row).cloned() else { return div().into_any_element() };
        match col {
            0 => h_flex()
                .gap(px(10.))
                .min_w_0()
                .child(ui::icon(IconName::Network).small().text_color(Palette::muted()))
                .child(div().truncate().font_weight(FontWeight::MEDIUM).child(n.name.clone()))
                .when(n.is_built_in(), |d| d.child(ui::tag("built-in", Palette::grey_bg(), Palette::text2())))
                .when(n.internal, |d| d.child(ui::tag("internal", Palette::grey_bg(), Palette::text2())))
                .into_any_element(),
            1 => div().text_color(Palette::muted()).child(n.driver.clone()).into_any_element(),
            2 => ui::mono(n.subnet.clone().unwrap_or_else(|| "—".into()), cx).text_color(Palette::text2()).into_any_element(),
            3 => div().w_full().text_right().text_color(Palette::text2()).child(n.members.len().to_string()).into_any_element(),
            _ => div().text_color(Palette::muted()).child(n.created.map(relative_time).unwrap_or_default()).into_any_element(),
        }
    })();
        ui::cell(el)
    }
    fn render_empty(&mut self, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        if self.state.read(cx).loaded { ui::empty("No networks", None) } else { ui::empty("Loading networks…", None) }
    }
}

struct CreateForm {
    name: Entity<InputState>,
    subnet: Entity<InputState>,
    gateway: Entity<InputState>,
}

pub struct NetworksView {
    state: Entity<AppState>,
    table: Entity<TableState<Rows>>,
    selected: Option<String>,
    form: CreateForm,
    internal: Entity<bool>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Nav> for NetworksView {}

impl NetworksView {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let table = cx.new(|cx| TableState::new(Rows { rows: vec![], state: state.clone() }, window, cx).col_movable(false).sortable(false));
        let form = CreateForm {
            name: cx.new(|cx| InputState::new(window, cx).placeholder("Name")),
            subnet: cx.new(|cx| InputState::new(window, cx).placeholder("Subnet, such as 172.30.0.0/16 (optional)")),
            gateway: cx.new(|cx| InputState::new(window, cx).placeholder("Gateway (optional)")),
        };
        let internal = cx.new(|_| false);
        let subs = vec![
            cx.observe(&state, |this, _, cx| this.rebuild(cx)),
            cx.subscribe(&table, |this, table, ev: &TableEvent, cx| {
                if let TableEvent::SelectRow(row) = ev {
                    this.selected = table.read(cx).delegate().rows.get(*row).map(|n| n.id.clone());
                    cx.notify();
                }
            }),
        ];
        let mut this = Self { state, table, selected: None, form, internal, _subs: subs };
        this.rebuild(cx);
        this
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected.clone();
        self.table.update(cx, |t, cx| {
            t.delegate_mut().rebuild(cx);
            match selected.as_ref().and_then(|id| t.delegate().rows.iter().position(|n| &n.id == id)) {
                Some(ix) => {
                    if t.selected_row() != Some(ix) {
                        t.set_selected_row(ix, cx)
                    }
                }
                None => t.clear_selection(cx),
            }
            t.refresh(cx);
        });
        cx.notify();
    }

    pub fn select(&mut self, id: &str, cx: &mut Context<Self>) {
        self.selected = Some(id.to_string());
        self.table.update(cx, |t, cx| {
            if let Some(ix) = t.delegate().rows.iter().position(|n| n.id == id) {
                t.set_selected_row(ix, cx);
                t.scroll_to_row(ix, cx);
            }
        });
        cx.notify();
    }

    fn open_create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for i in [&self.form.name, &self.form.subnet, &self.form.gateway] {
            i.update(cx, |i, cx| i.set_value("", window, cx));
        }
        self.internal.update(cx, |v, _| *v = false);
        let (name, subnet, gateway) = (self.form.name.clone(), self.form.subnet.clone(), self.form.gateway.clone());
        let internal = self.internal.clone();
        let state = self.state.clone();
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
                        s.perform("create-network", format!("Couldn't create {name}"), move |d| async move {
                            api::create_network(&d, &n, "bridge", &subnet, &gateway, internal).await?;
                            Ok(Some(format!("Created {n}.")))
                        }, cx)
                    });
                    true
                })
        });
        self.form.name.update(cx, |i, cx| i.focus(window, cx));
    }

    fn render_details(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let Some(n) = self.selected.as_ref().and_then(|id| s.networks.iter().find(|n| &n.id == id)).cloned() else {
            return ui::empty("No network selected", Some("Pick a network to see its details.".into())).into_any_element();
        };
        let state = self.state.clone();
        let id = n.id.clone();
        let section = |t: &'static str| div().pt(px(16.)).pb(px(6.)).child(ui::caps(t));
        let members: Vec<_> = n.members.iter().map(|m| (m.clone(), s.containers.iter().find(|c| c.id == m.id).cloned())).collect();
        let n2 = n.clone();
        v_flex()
            .id("network-details")
            .size_full()
            .overflow_y_scroll()
            .p(px(16.))
            .gap(px(4.))
            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(n.name.clone()))
            .child(ui::muted(format!("{} · {}", n.driver, n.scope)).text_size(px(12.)))
            .child(
                h_flex()
                    .gap(px(6.))
                    .pt(px(10.))
                    .child(Button::new("net-copy").outline().small().icon(ui::icon(IconName::Copy)).label("Copy ID").on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(id.clone()))
                    }))
                    .child(ui::icon_button("net-del", IconName::Trash, "Delete").disabled(n.is_built_in()).on_click(move |_, w, cx| delete(&state, &n2, w, cx))),
            )
            .child(section("DETAILS"))
            .child(ui::details(
                vec![
                    ("Network ID", ui::mono_value(n.short_id().to_string(), cx)),
                    ("Subnet", ui::mono_value(n.subnet.clone().unwrap_or_else(|| "—".into()), cx)),
                    ("Gateway", ui::mono_value(n.gateway.clone().unwrap_or_else(|| "—".into()), cx)),
                    ("Internal", ui::text_value(if n.internal { "Yes" } else { "No" })),
                    ("Created", ui::text_value(n.created.map(short_time).unwrap_or_else(|| "—".into()))),
                ],
                90.,
            ))
            .child(section("CONTAINERS"))
            .when(members.is_empty(), |d| d.child(ui::muted("No containers are connected.")))
            .children(members.into_iter().map(|(m, c)| {
                let id = m.id.clone();
                h_flex()
                    .id(SharedString::from(format!("member-{}", m.id)))
                    .gap(px(8.))
                    .p(px(8.))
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

impl Render for NetworksView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let unused = s.networks.iter().filter(|n| !n.is_built_in() && n.members.is_empty()).count();
        let summary = format!("{} networks · {unused} not used", s.networks.len());
        let busy = s.busy.contains("prune-networks");
        let state = self.state.clone();
        h_flex()
            .size_full()
            .bg(Palette::editor())
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(
                        ui::page_header("Networks", summary)
                            .child(Button::new("create-network").outline().small().icon(ui::icon(IconName::Plus)).label("Create…").on_click(cx.listener(|this, _, w, cx| this.open_create(w, cx))))
                            .child(
                                Button::new("prune-networks")
                                    .outline()
                                    .small()
                                    .icon(ui::icon(IconName::Trash))
                                    .label("Remove unused")
                                    .loading(busy)
                                    .disabled(unused == 0)
                                    .on_click(move |_, w, cx| {
                                        let s2 = state.clone();
                                        confirm(&state, "Remove unused networks?", "Networks no container is connected to are deleted.", "Remove", w, cx, move |_, cx| {
                                            s2.update(cx, |s, cx| {
                                                s.perform("prune-networks", "Couldn't remove unused networks", |d| async move {
                                                    let n = api::prune_networks(&d).await?;
                                                    Ok(Some(match n {
                                                        0 => "There were no unused networks.".into(),
                                                        1 => "Removed 1 unused network.".into(),
                                                        n => format!("Removed {n} unused networks."),
                                                    }))
                                                }, cx)
                                            })
                                        });
                                    }),
                            ),
                    )
                    .child(div().flex_1().min_h_0().px(px(12.)).pb(px(12.)).child(DataTable::new(&self.table).with_size(px(34.)))),
            )
            .child(div().w(px(360.)).flex_none().h_full().bg(Palette::panel()).border_l_1().border_color(Palette::border()).child(self.render_details(cx)))
    }
}
