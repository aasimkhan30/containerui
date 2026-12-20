//! Volumes: the list, and details for the selected one.

use containerui_core::api;
use containerui_core::model::{Container, Volume};
use containerui_core::util::{format_size, relative_time, short_time};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::dialog::DialogButtonProps;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableEvent, TableState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::component::Disableable as _;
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

pub struct Rows {
    rows: Vec<(Volume, usize)>,
    state: Entity<AppState>,
}

impl Rows {
    fn rebuild(&mut self, cx: &App) {
        let s = self.state.read(cx);
        let mut rows: Vec<(Volume, usize)> = s.volumes.iter().map(|v| (v.clone(), users(&s.containers, &v.name).len())).collect();
        rows.sort_by(|a, b| a.0.is_anonymous().cmp(&b.0.is_anonymous()).then(a.0.name.cmp(&b.0.name)));
        self.rows = rows;
    }
}

fn delete(state: &Entity<AppState>, name: String, window: &mut Window, cx: &mut App) {
    let s = state.clone();
    confirm(state, format!("Delete {name}?"), "Everything stored in it is lost.", "Delete", window, cx, move |_, cx| {
        let n = name.clone();
        s.update(cx, |s, cx| {
            s.perform(format!("volume:{n}"), format!("Couldn't delete {n}"), move |d| async move {
                api::remove_volume(&d, &n).await?;
                Ok(Some(format!("Deleted {n}.")))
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
            0 => Column::new("name", "Name").width(px(360.)).min_width(px(180.)),
            1 => Column::new("driver", "Driver").width(px(90.)),
            2 => Column::new("size", "Size").width(px(90.)).text_right(),
            3 => Column::new("used", "Used by").width(px(120.)),
            _ => Column::new("created", "Created").width(px(130.)),
        }
    }
    fn cell_label(&self, row: usize, col: usize, _: &App) -> Option<SharedString> {
        let (v, used) = self.rows.get(row)?;
        Some(match col {
            0 => v.name.clone().into(),
            1 => v.driver.clone().into(),
            2 => v.size.map(format_size).unwrap_or_default().into(),
            3 => used_label(*used).into(),
            _ => v.created.map(relative_time).unwrap_or_default().into(),
        })
    }
    fn context_menu(&mut self, row: usize, menu: PopupMenu, _: &mut Window, _: &mut Context<TableState<Self>>) -> PopupMenu {
        let Some((v, _)) = self.rows.get(row) else { return menu };
        let (n1, n2) = (v.name.clone(), v.name.clone());
        let state = self.state.clone();
        menu.item(PopupMenuItem::new("Copy name").icon(ui::icon(IconName::Copy)).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(n1.clone()))))
            .separator()
            .item(PopupMenuItem::new("Delete").icon(ui::icon(IconName::Trash)).danger().on_click(move |_, w, cx| delete(&state, n2.clone(), w, cx)))
    }
    fn render_td(&mut self, row: usize, col: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let el: AnyElement = (|| -> AnyElement {
        let Some((v, used)) = self.rows.get(row).cloned() else { return div().into_any_element() };
        match col {
            0 => h_flex()
                .gap(px(10.))
                .min_w_0()
                .child(ui::icon(IconName::Database).small().text_color(Palette::muted()))
                .child(
                    div()
                        .truncate()
                        .when(v.is_anonymous(), |d| d.font_family(cx.theme().mono_font_family.clone()).text_size(px(12.)).text_color(Palette::text2()))
                        .when(!v.is_anonymous(), |d| d.font_weight(FontWeight::MEDIUM))
                        .child(if v.is_anonymous() { v.name[..12.min(v.name.len())].to_string() } else { v.name.clone() }),
                )
                .into_any_element(),
            1 => div().text_color(Palette::muted()).child(v.driver.clone()).into_any_element(),
            2 => div().w_full().text_right().text_color(Palette::text2()).child(v.size.map(format_size).unwrap_or_else(|| "—".into())).into_any_element(),
            3 => div().text_color(if used == 0 { Palette::yellow() } else { Palette::muted() }).child(used_label(used)).into_any_element(),
            _ => div().text_color(Palette::muted()).child(v.created.map(relative_time).unwrap_or_default()).into_any_element(),
        }
    })();
        ui::cell(el)
    }
    fn render_empty(&mut self, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        if self.state.read(cx).loaded { ui::empty("No volumes", Some("Volumes keep data after a container is removed.".into())) } else { ui::empty("Loading volumes…", None) }
    }
}

fn used_label(n: usize) -> String {
    match n {
        0 => "Not used".into(),
        1 => "1 container".into(),
        n => format!("{n} containers"),
    }
}

pub struct VolumesView {
    state: Entity<AppState>,
    table: Entity<TableState<Rows>>,
    selected: Option<String>,
    create: Entity<InputState>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Nav> for VolumesView {}

impl VolumesView {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let table = cx.new(|cx| TableState::new(Rows { rows: vec![], state: state.clone() }, window, cx).col_movable(false).sortable(false));
        let create = cx.new(|cx| InputState::new(window, cx).placeholder("Name"));
        let subs = vec![
            cx.observe(&state, |this, _, cx| this.rebuild(cx)),
            cx.subscribe(&table, |this, table, ev: &TableEvent, cx| {
                if let TableEvent::SelectRow(row) = ev {
                    this.selected = table.read(cx).delegate().rows.get(*row).map(|(v, _)| v.name.clone());
                    cx.notify();
                }
            }),
        ];
        let mut this = Self { state, table, selected: None, create, _subs: subs };
        this.rebuild(cx);
        this
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected.clone();
        self.table.update(cx, |t, cx| {
            t.delegate_mut().rebuild(cx);
            match selected.as_ref().and_then(|n| t.delegate().rows.iter().position(|(v, _)| &v.name == n)) {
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

    pub fn select(&mut self, name: &str, cx: &mut Context<Self>) {
        self.selected = Some(name.to_string());
        self.table.update(cx, |t, cx| {
            if let Some(ix) = t.delegate().rows.iter().position(|(v, _)| v.name == name) {
                t.set_selected_row(ix, cx);
                t.scroll_to_row(ix, cx);
            }
        });
        cx.notify();
    }

    fn open_create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.create.clone();
        let state = self.state.clone();
        input.update(cx, |i, cx| i.set_value("", window, cx));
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
                        s.perform("create-volume", format!("Couldn't create {name}"), move |d| async move {
                            api::create_volume(&d, &n).await?;
                            Ok(Some(format!("Created {n}.")))
                        }, cx)
                    });
                    true
                })
        });
        self.create.update(cx, |i, cx| i.focus(window, cx));
    }

    fn render_details(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let Some(v) = self.selected.as_ref().and_then(|n| s.volumes.iter().find(|v| &v.name == n)).cloned() else {
            return ui::empty("No volume selected", Some("Pick a volume to see its details.".into())).into_any_element();
        };
        let users: Vec<Container> = users(&s.containers, &v.name).into_iter().cloned().collect();
        let state = self.state.clone();
        let name = v.name.clone();
        let copy = v.name.clone();
        let section = |t: &'static str| div().pt(px(16.)).pb(px(6.)).child(ui::caps(t));
        let mut labels: Vec<_> = v.labels.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        labels.sort();
        v_flex()
            .id("volume-details")
            .size_full()
            .overflow_y_scroll()
            .p(px(16.))
            .gap(px(4.))
            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(v.name.clone()))
            .child(ui::muted(format!("{} · {}", v.driver, v.size.map(format_size).unwrap_or_else(|| "size unknown".into()))).text_size(px(12.)))
            .child(
                h_flex()
                    .gap(px(6.))
                    .pt(px(10.))
                    .child(Button::new("vol-copy").outline().small().icon(ui::icon(IconName::Copy)).label("Copy name").on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                    }))
                    .child(ui::icon_button("vol-del", IconName::Trash, "Delete").on_click(move |_, w, cx| delete(&state, name.clone(), w, cx))),
            )
            .child(section("DETAILS"))
            .child(ui::details(
                vec![
                    ("Mount point", ui::mono_value(v.mountpoint.clone(), cx)),
                    ("Driver", ui::text_value(v.driver.clone())),
                    ("Created", ui::text_value(v.created.map(short_time).unwrap_or_else(|| "—".into()))),
                ],
                100.,
            ))
            .child(section("USED BY"))
            .when(users.is_empty(), |d| d.child(ui::muted("No containers use this volume.")))
            .children(users.into_iter().map(|c| {
                let id = c.id.clone();
                h_flex()
                    .id(SharedString::from(format!("vuser-{}", c.id)))
                    .gap(px(8.))
                    .p(px(8.))
                    .mb(px(4.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(Palette::divider())
                    .cursor_pointer()
                    .hover(|s| s.bg(Palette::hover()))
                    .child(ui::dot(ui::state_color(c.state), 8.))
                    .child(div().flex_1().truncate().child(c.name.clone()))
                    .child(ui::chip(c.state_label(), c.state))
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Nav::OpenContainer(id.clone(), None))))
            }))
            .when(!labels.is_empty(), |el| {
                el.child(section("LABELS")).children(labels.into_iter().map(|(k, v)| {
                    v_flex().py(px(3.)).child(ui::mono(k, cx).text_color(Palette::muted())).child(ui::mono(v, cx).text_color(Palette::text2()))
                }))
            })
            .into_any_element()
    }
}

impl Render for VolumesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let total: i64 = s.volumes.iter().filter_map(|v| v.size).sum();
        let unused = s.volumes.iter().filter(|v| users(&s.containers, &v.name).is_empty()).count();
        let summary = format!("{} volumes · {} · {unused} not used", s.volumes.len(), format_size(total));
        let busy = s.busy.contains("prune-volumes");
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
                        ui::page_header("Volumes", summary)
                            .child(Button::new("create-volume").outline().small().icon(ui::icon(IconName::Plus)).label("Create…").on_click(cx.listener(|this, _, w, cx| this.open_create(w, cx))))
                            .child(
                                Button::new("prune-volumes")
                                    .outline()
                                    .small()
                                    .icon(ui::icon(IconName::Trash))
                                    .label("Remove unused")
                                    .loading(busy)
                                    .disabled(unused == 0)
                                    .on_click(move |_, w, cx| {
                                        let s2 = state.clone();
                                        confirm(
                                            &state,
                                            format!("Remove {unused} unused volume{}?", if unused == 1 { "" } else { "s" }),
                                            "Everything stored in them is lost.",
                                            "Remove",
                                            w,
                                            cx,
                                            move |_, cx| {
                                                s2.update(cx, |s, cx| {
                                                    s.perform("prune-volumes", "Couldn't remove unused volumes", |d| async move {
                                                        let freed = api::prune_volumes(&d).await?;
                                                        Ok(Some(format!("Removed unused volumes and freed {}.", format_size(freed))))
                                                    }, cx)
                                                })
                                            },
                                        );
                                    }),
                            ),
                    )
                    .child(div().flex_1().min_h_0().px(px(12.)).pb(px(12.)).child(DataTable::new(&self.table).with_size(px(34.)))),
            )
            .child(div().w(px(360.)).flex_none().h_full().bg(Palette::panel()).border_l_1().border_color(Palette::border()).child(self.render_details(cx)))
    }
}
