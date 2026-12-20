//! The Containers tab: every container, grouped by Compose project, with CPU and memory for running ones.

use std::collections::{BTreeMap, HashSet};

use containerui_core::model::{Container, ports_label};
use containerui_core::util::format_size;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableEvent, TableState};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::component::Disableable as _;
use gpui_kit::*;

use crate::confirm::confirm;
use crate::nav::{ContainerTab, Nav, Navigate, RunPrefill, emitter};
use crate::state::{AppState, ComposeAction};
use crate::theme::Palette;
use crate::ui;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    All,
    Running,
    Stopped,
}

pub const STANDALONE: &str = "Standalone";

#[derive(Clone)]
enum Row {
    Group { name: String, running: usize, total: usize, project: bool, collapsed: bool },
    Item { c: Container, cpu: String, mem: String, busy: bool },
}

pub struct Rows {
    rows: Vec<Row>,
    state: Entity<AppState>,
    nav: Navigate,
    collapsed: HashSet<String>,
}

/// Containers grouped by Compose project, projects first, standalone containers last.
pub fn groups(list: &[Container]) -> Vec<(String, bool, Vec<Container>)> {
    let mut projects: BTreeMap<String, Vec<Container>> = BTreeMap::new();
    let mut standalone = vec![];
    for c in list {
        match c.compose_project() {
            Some(p) => projects.entry(p.to_string()).or_default().push(c.clone()),
            None => standalone.push(c.clone()),
        }
    }
    let mut out: Vec<(String, bool, Vec<Container>)> = projects.into_iter().map(|(k, v)| (k, true, v)).collect();
    if !standalone.is_empty() {
        out.push((STANDALONE.into(), false, standalone));
    }
    out
}

/// Start, stop, restart or take down every container in a Compose project.
pub fn project_menu(state: Entity<AppState>, project: String, menu: PopupMenu) -> PopupMenu {
    Rows::project_menu(state, project, menu)
}

impl Rows {
    fn rebuild(&mut self, filter: Filter, query: &str, cx: &App) {
        let state = self.state.read(cx);
        let q = query.trim().to_lowercase();
        let keep = |c: &Container| {
            let f = match filter {
                Filter::All => true,
                Filter::Running => c.is_running(),
                Filter::Stopped => !c.is_running(),
            };
            f && (q.is_empty() || c.name.to_lowercase().contains(&q) || c.image.to_lowercase().contains(&q))
        };
        self.rows.clear();
        for (name, project, members) in groups(&state.containers) {
            let shown: Vec<&Container> = members.iter().filter(|c| keep(c)).collect();
            if shown.is_empty() {
                continue;
            }
            let collapsed = self.collapsed.contains(&name);
            self.rows.push(Row::Group {
                running: members.iter().filter(|c| c.is_running()).count(),
                total: members.len(),
                name: name.clone(),
                project,
                collapsed,
            });
            if collapsed {
                continue;
            }
            for c in shown {
                let u = state.usage.get(&c.id);
                self.rows.push(Row::Item {
                    cpu: u.map(|u| format!("{:.1}%", u.cpu_percent)).unwrap_or_else(|| "—".into()),
                    mem: u.map(|u| format_size(u.memory as i64)).unwrap_or_else(|| "—".into()),
                    busy: state.busy.contains(&c.id),
                    c: c.clone(),
                });
            }
        }
    }

    fn container(&self, row: usize) -> Option<&Container> {
        match self.rows.get(row)? {
            Row::Item { c, .. } => Some(c),
            _ => None,
        }
    }

    fn item_menu(state: Entity<AppState>, nav: Navigate, c: Container, menu: PopupMenu) -> PopupMenu {
        let id = c.id.clone();
        let running = c.is_running();
        let (s1, s2, s3, s4) = (state.clone(), state.clone(), state.clone(), state.clone());
        let (i1, i2, i3, i4, i5, i6) = (id.clone(), id.clone(), id.clone(), id.clone(), id.clone(), id.clone());
        let (n1, n2, n3) = (nav.clone(), nav.clone(), nav.clone());
        let name = c.name.clone();
        let image = c.image.clone();
        menu.item(PopupMenuItem::new("Open").icon(ui::icon(IconName::PanelRight)).on_click(move |_, w, cx| n1(Nav::OpenContainer(i1.clone(), None), w, cx)))
            .item(PopupMenuItem::new("Logs").icon(ui::icon(IconName::ScrollText)).on_click(move |_, w, cx| {
                n2(Nav::OpenContainer(i2.clone(), Some(ContainerTab::Logs)), w, cx)
            }))
            .item(PopupMenuItem::new("Open terminal").icon(ui::icon(IconName::SquareTerminal)).disabled(!running).on_click(move |_, _, cx| {
                s1.update(cx, |s, cx| s.open_terminal(&i3, cx))
            }))
            .separator()
            .item(PopupMenuItem::new(if running { "Stop" } else { "Start" }).icon(ui::icon(if running { IconName::Square } else { IconName::Play })).on_click(
                move |_, _, cx| {
                    s2.update(cx, |s, cx| if running { s.stop_container(&i4, cx) } else { s.start_container(&i4, cx) })
                },
            ))
            .item(PopupMenuItem::new("Restart").icon(ui::icon(IconName::RotateCw)).on_click(move |_, _, cx| s3.update(cx, |s, cx| s.restart_container(&i5, cx))))
            .item(PopupMenuItem::new("Run another like this").icon(ui::icon(IconName::Copy)).on_click(move |_, w, cx| {
                n3(Nav::Run(RunPrefill { image: Some(image.clone()), name: None }), w, cx)
            }))
            .separator()
            .item(PopupMenuItem::new("Delete").icon(ui::icon(IconName::Trash)).danger().on_click(move |_, w, cx| {
                let s = s4.clone();
                let id = i6.clone();
                confirm(&s4, format!("Delete {name}?"), "Its files are removed too. Volumes are kept.", "Delete", w, cx, move |_, cx| {
                    s.update(cx, |s, cx| s.remove_container(&id, cx))
                });
            }))
    }

    fn project_menu(state: Entity<AppState>, project: String, menu: PopupMenu) -> PopupMenu {
        let act = move |a: ComposeAction| {
            let s = state.clone();
            let p = project.clone();
            move |_: &ClickEvent, w: &mut Window, cx: &mut App| {
                if a == ComposeAction::Down {
                    let s2 = s.clone();
                    let p2 = p.clone();
                    confirm(&s, format!("Take down {p}?"), "Its containers and networks are removed. Volumes are kept.", "Take down", w, cx, move |_, cx| {
                        s2.update(cx, |s, cx| s.compose(&p2, a, cx))
                    });
                } else {
                    s.update(cx, |s, cx| s.compose(&p, a, cx));
                }
            }
        };
        menu.item(PopupMenuItem::new("Start all").icon(ui::icon(IconName::Play)).on_click(act(ComposeAction::Start)))
            .item(PopupMenuItem::new("Stop all").icon(ui::icon(IconName::Square)).on_click(act(ComposeAction::Stop)))
            .item(PopupMenuItem::new("Restart all").icon(ui::icon(IconName::RotateCw)).on_click(act(ComposeAction::Restart)))
            .separator()
            .item(PopupMenuItem::new("Take down").icon(ui::icon(IconName::Trash)).danger().on_click(act(ComposeAction::Down)))
    }
}

impl TableDelegate for Rows {
    fn columns_count(&self, _: &App) -> usize {
        6
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, col: usize, _: &App) -> Column {
        match col {
            0 => Column::new("name", "Name").width(px(380.)).min_width(px(200.)),
            1 => Column::new("ports", "Ports").width(px(160.)),
            2 => Column::new("status", "Status").width(px(220.)),
            3 => Column::new("cpu", "CPU").width(px(80.)).text_right(),
            4 => Column::new("memory", "Memory").width(px(100.)).text_right(),
            _ => Column::new("actions", "").width(px(120.)).resizable(false),
        }
    }

    fn render_tr(&mut self, row: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> Stateful<Div> {
        match self.rows.get(row) {
            Some(Row::Item { c, .. }) => div().id(SharedString::from(format!("c-{}", c.id))).group("crow"),
            Some(Row::Group { name, .. }) => div().id(SharedString::from(format!("g-{name}"))).group("crow"),
            None => div().id(("row", row)),
        }
    }

    fn cell_label(&self, row: usize, col: usize, _: &App) -> Option<SharedString> {
        match (self.rows.get(row)?, col) {
            (Row::Group { name, running, total, .. }, 0) => Some(format!("{name}, {running} of {total} running").into()),
            (Row::Item { c, .. }, 0) => Some(c.name.clone().into()),
            (Row::Item { c, .. }, 1) => Some(ports_label(&c.ports).into()),
            (Row::Item { c, .. }, 2) => Some(c.state_label().into()),
            (Row::Item { cpu, .. }, 3) => Some(cpu.clone().into()),
            (Row::Item { mem, .. }, 4) => Some(mem.clone().into()),
            _ => None,
        }
    }

    fn context_menu(&mut self, row: usize, menu: PopupMenu, _: &mut Window, _: &mut Context<TableState<Self>>) -> PopupMenu {
        match self.rows.get(row) {
            Some(Row::Item { c, .. }) => Self::item_menu(self.state.clone(), self.nav.clone(), c.clone(), menu),
            Some(Row::Group { name, project: true, .. }) => Self::project_menu(self.state.clone(), name.clone(), menu),
            _ => menu,
        }
    }

    fn render_td(&mut self, row: usize, col: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let el: AnyElement = (|| -> AnyElement {
        let Some(r) = self.rows.get(row).cloned() else { return div().into_any_element() };
        match r {
            Row::Group { name, running, total, project, collapsed } => match col {
                0 => {
                    let key = name.clone();
                    h_flex()
                        .id(SharedString::from(format!("toggle-{name}")))
                        .gap(px(8.))
                        .cursor_pointer()
                        .child(ui::icon(if collapsed { IconName::ChevronRight } else { IconName::ChevronDown }).small().text_color(Palette::muted()))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(name.clone()))
                        .child(div().text_color(Palette::muted()).child(format!("{running} of {total} running")))
                        .on_click(cx.listener(move |table, _, _, cx| {
                            cx.stop_propagation();
                            let d = table.delegate_mut();
                            if !d.collapsed.remove(&key) {
                                d.collapsed.insert(key.clone());
                            }
                            cx.emit(TableEvent::SelectRow(usize::MAX));
                            cx.notify();
                        }))
                        .into_any_element()
                }
                5 if project => {
                    let state = self.state.clone();
                    let p = name.clone();
                    h_flex()
                        .w_full()
                        .justify_end()
                        .child(
                            Button::new(SharedString::from(format!("pmenu-{name}")))
                                .ghost()
                                .small()
                                .icon(ui::icon(IconName::Ellipsis))
                                .tooltip("Project actions")
                                .accessibility_label(format!("Actions for {name}"))
                                .dropdown_menu(move |menu, _, _| Self::project_menu(state.clone(), p.clone(), menu)),
                        )
                        .into_any_element()
                }
                _ => div().into_any_element(),
            },
            Row::Item { c, cpu, mem, busy } => match col {
                0 => h_flex()
                    .gap(px(12.))
                    .pl(px(18.))
                    .min_w_0()
                    .child(ui::dot(ui::state_color(c.state), 8.))
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(c.name.clone()))
                            .child(div().text_size(px(12.)).text_color(Palette::muted()).truncate().child(c.image.clone())),
                    )
                    .into_any_element(),
                1 => ui::mono(ports_label(&c.ports), cx).text_color(Palette::text2()).truncate().into_any_element(),
                2 => h_flex()
                    .gap(px(8.))
                    .child(ui::chip(c.state_label(), c.state))
                    .child(div().text_size(px(12.)).text_color(Palette::muted()).truncate().child(c.since()))
                    .into_any_element(),
                3 => ui::mono(cpu, cx).w_full().text_right().text_color(Palette::text2()).into_any_element(),
                4 => ui::mono(mem, cx).w_full().text_right().text_color(Palette::text2()).into_any_element(),
                _ => {
                    let running = c.is_running();
                    let (s1, s2, nav) = (self.state.clone(), self.state.clone(), self.nav.clone());
                    let (id1, id2) = (c.id.clone(), c.id.clone());
                    let menu_c = c.clone();
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap(px(2.))
                        .invisible()
                        .group_hover("crow", |s| s.visible())
                        .child(
                            Button::new(SharedString::from(format!("run-{}", c.id)))
                                .ghost()
                                .small()
                                .loading(busy)
                                .icon(ui::icon(if running { IconName::Square } else { IconName::Play }).text_color(Palette::accent()))
                                .tooltip(if running { "Stop" } else { "Start" })
                                .accessibility_label(format!("{} {}", if running { "Stop" } else { "Start" }, c.name))
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    s1.update(cx, |s, cx| if running { s.stop_container(&id1, cx) } else { s.start_container(&id1, cx) })
                                }),
                        )
                        .child(
                            Button::new(SharedString::from(format!("logs-{}", c.id)))
                                .ghost()
                                .small()
                                .icon(ui::icon(IconName::ScrollText))
                                .tooltip("Logs")
                                .accessibility_label(format!("Logs for {}", c.name))
                                .on_click(move |_, w, cx| {
                                    cx.stop_propagation();
                                    nav(Nav::OpenContainer(id2.clone(), Some(ContainerTab::Logs)), w, cx)
                                }),
                        )
                        .child(
                            Button::new(SharedString::from(format!("more-{}", c.id)))
                                .ghost()
                                .small()
                                .icon(ui::icon(IconName::Ellipsis))
                                .tooltip("More")
                                .accessibility_label(format!("More actions for {}", c.name))
                                .dropdown_menu({
                                    let nav = self.nav.clone();
                                    move |menu, _, _| Self::item_menu(s2.clone(), nav.clone(), menu_c.clone(), menu)
                                }),
                        )
                        .into_any_element()
                }
            },
        }
    })();
        ui::cell(el)
    }

    fn render_empty(&mut self, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let s = self.state.read(cx);
        if !s.loaded {
            ui::empty("Loading containers…", None)
        } else if s.containers.is_empty() {
            ui::empty("No containers yet", Some("Run one from an image with the Run button.".into()))
        } else {
            ui::empty("Nothing matches", Some("Change the filter to see more containers.".into()))
        }
    }
}

pub struct ContainersView {
    state: Entity<AppState>,
    table: Entity<TableState<Rows>>,
    filter: Filter,
    query: String,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Nav> for ContainersView {}

impl ContainersView {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let nav = emitter(cx);
        let rows = Rows { rows: vec![], state: state.clone(), nav, collapsed: HashSet::new() };
        let table = cx.new(|cx| TableState::new(rows, window, cx).col_movable(false).sortable(false));
        let subs = vec![
            cx.observe(&state, |this, _, cx| this.rebuild(cx)),
            cx.subscribe(&table, |this, table, ev: &TableEvent, cx| match ev {
                TableEvent::DoubleClickedRow(row) => {
                    if let Some(c) = table.read(cx).delegate().container(*row) {
                        cx.emit(Nav::OpenContainer(c.id.clone(), None));
                    }
                }
                TableEvent::SelectRow(usize::MAX) => this.rebuild(cx),
                _ => {}
            }),
        ];
        let mut this = Self { state, table, filter: Filter::All, query: String::new(), _subs: subs };
        this.rebuild(cx);
        this
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let (filter, query) = (self.filter, self.query.clone());
        self.table.update(cx, |t, cx| {
            let selected = t.selected_row().and_then(|r| t.delegate().container(r).map(|c| c.id.clone()));
            t.delegate_mut().rebuild(filter, &query, cx);
            match selected.and_then(|id| t.delegate().rows.iter().position(|r| matches!(r, Row::Item { c, .. } if c.id == id))) {
                Some(ix) => t.set_selected_row(ix, cx),
                None => t.clear_selection(cx),
            }
            t.refresh(cx);
            cx.notify();
        });
        cx.notify();
    }

    pub fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.query = query;
        self.rebuild(cx);
    }

    pub fn select(&mut self, id: &str, cx: &mut Context<Self>) {
        self.table.update(cx, |t, cx| {
            if let Some(ix) = t.delegate().rows.iter().position(|r| matches!(r, Row::Item { c, .. } if c.id == id)) {
                t.set_selected_row(ix, cx);
                t.scroll_to_row(ix, cx);
            }
        });
    }
}

impl Render for ContainersView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let summary = format!("{} running · {} total", s.running_count(), s.containers.len());
        let stopped = s.containers.iter().filter(|c| !c.is_running()).count();
        let state = self.state.clone();
        v_flex()
            .size_full()
            .bg(Palette::editor())
            .child(
                ui::page_header("Containers", summary)
                    .child(ui::segmented(
                        "cfilter",
                        &[(Filter::All, "All"), (Filter::Running, "Running"), (Filter::Stopped, "Stopped")],
                        self.filter,
                        {
                            let view = cx.entity().downgrade();
                            move |f, _, cx| {
                                let _ = view.update(cx, |v, cx| {
                                    v.filter = f;
                                    v.rebuild(cx);
                                });
                            }
                        },
                    ))
                    .child(
                        Button::new("prune-containers")
                            .outline()
                            .small()
                            .icon(ui::icon(IconName::Trash))
                            .label("Remove stopped")
                            .disabled(stopped == 0)
                            .loading(s.busy.contains("prune-containers"))
                            .on_click(move |_, w, cx| {
                                let s2 = state.clone();
                                confirm(
                                    &state,
                                    format!("Remove {stopped} stopped container{}?", if stopped == 1 { "" } else { "s" }),
                                    "Their files are removed too. Volumes are kept.",
                                    "Remove",
                                    w,
                                    cx,
                                    move |_, cx| s2.update(cx, |s, cx| s.prune_containers(cx)),
                                );
                            }),
                    ),
            )
            .child(div().flex_1().min_h_0().px(px(12.)).pb(px(12.)).child(DataTable::new(&self.table).with_size(px(46.))))
    }
}
