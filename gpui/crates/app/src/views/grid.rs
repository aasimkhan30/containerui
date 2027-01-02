//! The table a list is shown in: its columns, what each row says in them, and sorting.

use std::cmp::Ordering;

use chrono::{DateTime, Utc};
use containerui_core::model::{Container, ContainerState, Image, Key, Network, Volume};
use containerui_core::settings::{ListLayout, SortBy};
use containerui_core::util::{format_size, relative_time, short_image};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu};
use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
use gpui_kit::component::{SelectionKey, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::nav::{Nav, Navigate, RunPrefill, Section};
use crate::search::marked;
use crate::state::AppState;
use crate::theme::Palette;
use crate::ui;
use crate::views::list::ListPage;
use crate::views::{containers, images, networks, volumes};

pub const ROW_HEIGHT: f32 = 42.;
/// The width of a row's own button.
const BUTTON_WIDTH: f32 = 64.;
/// The column of buttons at the end. It has no name, and can't be hidden or sorted by.
const ACTIONS: &str = "actions";

/// A column a list can show.
pub struct Col {
    /// What settings remember it by.
    pub key: &'static str,
    pub name: &'static str,
    width: f32,
    /// Whether it shows until the user says otherwise.
    usual: bool,
    /// Sizes and dates start with the biggest and the newest.
    biggest_first: bool,
}

const fn col(key: &'static str, name: &'static str, width: f32) -> Col {
    Col { key, name, width, usual: true, biggest_first: false }
}

impl Col {
    const fn hidden(mut self) -> Self {
        self.usual = false;
        self
    }

    const fn biggest_first(mut self) -> Self {
        self.biggest_first = true;
        self
    }
}

/// Every column of a list, in order. The name comes first and always shows.
pub fn columns(section: Section) -> &'static [Col] {
    const CONTAINERS: &[Col] = &[
        col("name", "Name", 200.),
        col("status", "Status", 170.),
        col("image", "Image", 210.),
        col("project", "Project", 130.),
        col("engine", "Engine", 130.),
        col("ports", "Ports", 84.),
        col("created", "Created", 130.).hidden().biggest_first(),
        col("id", "ID", 130.).hidden(),
    ];
    const IMAGES: &[Col] = &[
        col("name", "Name", 220.),
        col("used", "Used by", 120.).biggest_first(),
        col("engine", "Engine", 130.),
        col("created", "Created", 130.).biggest_first(),
        col("size", "Size", 90.).biggest_first(),
        col("id", "ID", 130.).hidden(),
    ];
    const VOLUMES: &[Col] = &[
        col("name", "Name", 220.),
        col("used", "Used by", 200.),
        col("engine", "Engine", 130.),
        col("created", "Created", 130.).biggest_first(),
        col("size", "Size", 90.).biggest_first(),
        col("driver", "Driver", 100.).hidden(),
    ];
    const NETWORKS: &[Col] = &[
        col("name", "Name", 220.),
        col("driver", "Driver", 100.),
        col("subnet", "Subnet", 160.),
        col("engine", "Engine", 130.),
        col("scope", "Scope", 90.).hidden(),
        col("created", "Created", 130.).hidden().biggest_first(),
        col("id", "ID", 130.).hidden(),
    ];
    match section {
        Section::Containers => CONTAINERS,
        Section::Images => IMAGES,
        Section::Volumes => VOLUMES,
        Section::Networks => NETWORKS,
    }
}

/// What a list has in it, which decides whether some columns are worth showing unasked.
#[derive(Clone, Copy, Default)]
pub struct Contents {
    pub several_engines: bool,
    pub projects: bool,
}

pub fn is_shown(col: &Col, layout: &ListLayout, contents: Contents) -> bool {
    col.key == "name"
        || layout.shown.get(col.key).copied().unwrap_or(match col.key {
            "engine" => contents.several_engines,
            "project" => contents.projects,
            _ => col.usual,
        })
}

/// The sort after a click on a column's header: its usual direction, the other one, then none.
pub fn next_sort(col: &Col, now: Option<&SortBy>) -> Option<SortBy> {
    let descending = match now.filter(|s| s.column == col.key) {
        None => col.biggest_first,
        Some(s) if s.descending == col.biggest_first => !col.biggest_first,
        Some(_) => return None,
    };
    Some(SortBy { column: col.key.into(), descending })
}

// ---- Rows ----

/// A thing in a list.
#[derive(Clone)]
pub enum Item {
    Container(Container),
    Image(Image),
    Volume(Volume),
    Network(Network),
}

/// What a cell is sorted by. Cells with nothing in them come last either way.
#[derive(Clone, Debug, PartialEq, PartialOrd)]
pub enum Order {
    Number(i64),
    Text(String),
    Missing,
}

pub struct Cell {
    text: SharedString,
    order: Order,
    color: Option<Hsla>,
}

impl Cell {
    fn text(text: impl Into<String>) -> Self {
        let text: String = text.into();
        let order = if text.is_empty() { Order::Missing } else { Order::Text(text.to_lowercase()) };
        Self { text: text.into(), order, color: None }
    }

    fn number(text: impl Into<SharedString>, n: Option<i64>) -> Self {
        Self { text: text.into(), order: n.map_or(Order::Missing, Order::Number), color: None }
    }

    fn time(t: Option<DateTime<Utc>>) -> Self {
        Self::number(t.map(relative_time).unwrap_or_default(), t.map(|t| t.timestamp()))
    }

    fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }
}

pub struct Row {
    pub item: Item,
    /// Tells rows apart, also those that stand for the same thing, such as an image with two tags.
    pub id: SharedString,
    /// One for each of the section's columns, shown or not.
    cells: Vec<Cell>,
    /// A word after the name, such as "Built in".
    note: Option<&'static str>,
    /// Where it goes while nothing is sorted by.
    usual_order: (bool, String, String, String),
}

/// What a row needs to know beyond the thing itself.
pub struct About {
    pub engine: String,
    /// Names of the containers that use it.
    pub used_by: Vec<String>,
}

impl Row {
    pub fn new(section: Section, item: Item, about: About) -> Self {
        let id = match &item {
            Item::Container(c) => ui::key_id("row", &c.key()),
            Item::Image(i) => format!("row-{}-{}-{}", i.engine, i.id, i.reference()).into(),
            Item::Volume(v) => ui::key_id("row", &v.key()),
            Item::Network(n) => ui::key_id("row", &n.key()),
        };
        let cells: Vec<Cell> = columns(section).iter().map(|c| cell(c.key, &item, &about)).collect();
        let note = match &item {
            Item::Container(_) => None,
            Item::Image(i) => i.is_dangling().then_some("No name"),
            Item::Volume(v) => v.is_anonymous().then_some("No name"),
            Item::Network(n) => n.is_built_in().then_some("Built in"),
        };
        // Projects stay together, ahead of what isn't in one, and things without a name come last.
        let (last, group) = match &item {
            Item::Container(c) => (c.compose_project().is_none(), c.compose_project().unwrap_or_default().to_lowercase()),
            _ => (note.is_some(), String::new()),
        };
        let usual_order = (last, group, cells[0].text.to_lowercase(), about.engine.to_lowercase());
        Self { item, id, cells, note, usual_order }
    }

    fn key(&self) -> Key {
        match &self.item {
            Item::Container(c) => c.key(),
            Item::Image(i) => i.key(),
            Item::Volume(v) => v.key(),
            Item::Network(n) => n.key(),
        }
    }

    pub fn name(&self) -> &SharedString {
        &self.cells[0].text
    }

    /// What a search looks through: the columns that show, and a name that is shown shortened.
    pub fn searchable(&self, shown: &[usize]) -> String {
        let mut text: Vec<&str> = shown.iter().map(|ix| self.cells[*ix].text.as_ref()).collect();
        match &self.item {
            Item::Volume(v) => text.push(&v.name),
            Item::Container(c) => text.push(&c.id),
            _ => {}
        }
        text.join(" ")
    }

    pub fn open(&self) -> Nav {
        let key = self.key();
        match &self.item {
            Item::Container(_) => Nav::OpenContainer(key, None),
            Item::Image(_) => Nav::ShowImage(key),
            Item::Volume(_) => Nav::ShowVolume(key),
            Item::Network(_) => Nav::ShowNetwork(key),
        }
    }
}

fn cell(column: &str, item: &Item, about: &About) -> Cell {
    if column == "engine" {
        return Cell::text(about.engine.clone());
    }
    match item {
        Item::Container(c) => match column {
            "name" => Cell::text(c.name.clone()),
            "status" => status(c),
            // One whose name is gone is known by its ID alone.
            "image" => Cell::text(match c.image.strip_prefix("sha256:") {
                Some(id) => id.get(..12).unwrap_or(id),
                None => short_image(&c.image),
            }),
            "project" => Cell::text(c.compose_project().unwrap_or_default()),
            "ports" => {
                let mut ports: Vec<u16> = c.ports.iter().filter_map(|p| p.public).collect();
                ports.sort_unstable();
                ports.dedup();
                let text: Vec<String> = ports.iter().map(u16::to_string).collect();
                Cell::number(text.join(", "), ports.first().map(|p| *p as i64))
            }
            "created" => Cell::time(c.created),
            _ => Cell::text(c.short_id()),
        },
        Item::Image(i) => match column {
            "name" => Cell::text(images::label(i)),
            "used" => {
                let n = about.used_by.len();
                let text = match n {
                    0 => String::new(),
                    1 => "1 container".into(),
                    n => format!("{n} containers"),
                };
                Cell::number(text, (n > 0).then_some(n as i64))
            }
            "created" => Cell::time(i.created),
            "size" => Cell::number(format_size(i.size), Some(i.size)),
            _ => Cell::text(i.short_id()),
        },
        Item::Volume(v) => match column {
            "name" => Cell::text(volumes::label(v)),
            "used" => Cell::text(about.used_by.join(", ")),
            "created" => Cell::time(v.created),
            "size" => Cell::number(v.size.map(format_size).unwrap_or_default(), v.size),
            _ => Cell::text(v.driver.clone()),
        },
        Item::Network(n) => match column {
            "name" => Cell::text(n.name.clone()),
            "driver" => Cell::text(n.driver.clone()),
            "subnet" => Cell::text(n.subnet.clone().unwrap_or_default()),
            "scope" => Cell::text(n.scope.clone()),
            "created" => Cell::time(n.created),
            _ => Cell::text(n.short_id()),
        },
    }
}

fn status(c: &Container) -> Cell {
    if c.failed() {
        return Cell::text("Stopped with an error").color(Palette::red_text());
    }
    match c.state {
        ContainerState::Running if c.status.contains("(unhealthy)") => Cell::text("Unhealthy").color(Palette::yellow()),
        ContainerState::Paused | ContainerState::Restarting | ContainerState::Removing => Cell::text(c.state.label()).color(Palette::yellow()),
        ContainerState::Exited => Cell::text("Stopped"),
        state => Cell::text(state.label()),
    }
}

/// Sorts rows by a column, or in their usual order. Equal rows stay in the usual order.
pub fn sort(rows: &mut [Row], section: Section, by: Option<&SortBy>) {
    rows.sort_by(|a, b| a.usual_order.cmp(&b.usual_order));
    let Some(by) = by else { return };
    let Some(ix) = columns(section).iter().position(|c| c.key == by.column) else { return };
    rows.sort_by(|a, b| compare(&a.cells[ix].order, &b.cells[ix].order, by.descending));
}

fn compare(a: &Order, b: &Order, descending: bool) -> Ordering {
    match (a, b) {
        (Order::Missing, _) | (_, Order::Missing) => (*a == Order::Missing).cmp(&(*b == Order::Missing)),
        _ => {
            let order = a.partial_cmp(b).unwrap_or(Ordering::Equal);
            if descending { order.reverse() } else { order }
        }
    }
}

// ---- The table ----

/// Feeds a list to GPUI Kit's table. [`ListPage`] fills it in and keeps it up to date.
pub struct Grid {
    pub page: WeakEntity<ListPage>,
    pub state: Entity<AppState>,
    pub section: Section,
    pub layout: ListLayout,
    /// The columns that show, by their place in [`columns`].
    pub shown: Vec<usize>,
    pub rows: Vec<Row>,
    /// What was searched for, to mark in the cells.
    pub words: Vec<String>,
}

impl Grid {
    /// The column at a place in the table. The buttons come after all of them.
    fn col(&self, ix: usize) -> Option<&'static Col> {
        self.shown.get(ix).map(|ix| &columns(self.section)[*ix])
    }

    fn navigator(&self) -> Navigate {
        let page = self.page.clone();
        std::rc::Rc::new(move |nav, _, cx| {
            let _ = page.update(cx, |_, cx| cx.emit(nav));
        })
    }

    /// Columns the user dragged to another width, after a drag. Widths are of the columns that show.
    pub fn take_widths(&mut self, widths: &[Pixels]) {
        let usual = |this: &Self, c: &Col| this.layout.widths.get(c.key).copied().unwrap_or(c.width);
        let moved: Vec<(usize, f32)> = widths.iter().take(self.shown.len()).enumerate().map(|(ix, w)| (ix, f32::from(*w))).collect();
        let changed = |this: &Self, ix: usize, w: f32| this.col(ix).is_some_and(|c| (usual(this, c) - w).abs() > 0.5);
        // The name takes the room that is left, so its width also changes when another one's does.
        let others: Vec<(usize, f32)> = moved.iter().copied().filter(|(ix, w)| *ix > 0 && changed(self, *ix, *w)).collect();
        let changes = if others.is_empty() { moved.into_iter().take(1).collect() } else { others };
        for (ix, w) in changes {
            if let Some(c) = self.col(ix) {
                self.layout.widths.insert(c.key.into(), w);
            }
        }
    }

    /// The button a row has of its own.
    fn action(&self, row: &Row, cx: &App) -> Option<Button> {
        let button = |label: &'static str| {
            Button::new(SharedString::from(format!("{}-action", row.id)))
                .outline()
                .small()
                .w(px(BUTTON_WIDTH))
                .label(label)
                .accessibility_label(format!("{label} {}", row.name()))
        };
        match &row.item {
            Item::Container(c) => {
                let (key, running, state) = (c.key(), c.is_running(), self.state.clone());
                let busy = self.state.read(cx).is_busy(&key);
                Some(button(if running { "Stop" } else { "Start" }).loading(busy).on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    state.update(cx, |s, cx| if running { s.stop_container(&key, cx) } else { s.start_container(&key, cx) })
                }))
            }
            Item::Image(i) if !i.is_dangling() => {
                let (nav, run) = (self.navigator(), RunPrefill { image: Some(i.reference()), name: None, engine: Some(i.engine.clone()) });
                Some(button("Run").on_click(move |_, w, cx| {
                    cx.stop_propagation();
                    nav(Nav::Run(run.clone()), w, cx)
                }))
            }
            _ => None,
        }
    }
}

fn item_menu(item: &Item, state: Entity<AppState>, nav: Navigate, menu: PopupMenu) -> PopupMenu {
    match item {
        Item::Container(c) => {
            let menu = containers::container_menu(state.clone(), nav, c, false, menu);
            match c.compose_project() {
                Some(project) => {
                    let menu = menu.separator().label(format!("All of {project}"));
                    containers::project_menu(state, project.to_string(), c.engine.clone(), menu)
                }
                None => menu,
            }
        }
        Item::Image(i) => images::menu(state, nav, i.clone(), menu),
        Item::Volume(v) => volumes::menu(state, v.key(), menu),
        Item::Network(n) => networks::menu(state, n.clone(), menu),
    }
}

impl TableDelegate for Grid {
    fn columns_count(&self, _: &App) -> usize {
        self.shown.len() + 1
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, ix: usize, _: &App) -> Column {
        let Some(c) = self.col(ix) else {
            let button = matches!(self.section, Section::Containers | Section::Images);
            return Column::new(ACTIONS, "Actions").width(px(if button { BUTTON_WIDTH + 52. } else { 48. })).fixed_right().resizable(false).movable(false).selectable(false);
        };
        let sort = match &self.layout.sort {
            Some(s) if s.column == c.key => {
                if s.descending { ColumnSort::Descending } else { ColumnSort::Ascending }
            }
            _ => ColumnSort::Default,
        };
        let width = self.layout.widths.get(c.key).copied().unwrap_or(c.width);
        Column::new(c.key, c.name).min_width(px(if ix == 0 { 140. } else { 60. })).width(px(width)).sort(sort)
    }

    /// The name takes the room the others leave, until it's given a width.
    fn fill_column(&self, ix: usize, _: &App) -> bool {
        ix == 0 && !self.layout.widths.contains_key("name")
    }

    /// The whole header sorts, not just the table's own little icon.
    fn render_th(&mut self, ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        let Some(c) = self.col(ix) else { return div().into_any_element() };
        let page = self.page.clone();
        div()
            .id(("sort", ix))
            .flex_1()
            .min_w_0()
            .truncate()
            .cursor_pointer()
            .hover(|s| s.text_color(Palette::text()))
            .child(c.name)
            .on_click(move |_, _, cx| {
                let _ = page.update(cx, |p, cx| p.sort_by(c, cx));
            })
            .into_any_element()
    }

    /// From the icon. The page decides what comes next, so both ways in go through the same steps.
    fn perform_sort(&mut self, ix: usize, _: ColumnSort, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        let Some(c) = self.col(ix) else { return };
        let page = self.page.clone();
        // The table is in the middle of an update, which the page's would be part of.
        cx.defer(move |cx| {
            let _ = page.update(cx, |p, cx| p.sort_by(c, cx));
        });
    }

    fn render_tr(&mut self, ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> Stateful<Div> {
        let (page, open) = (self.page.clone(), self.rows[ix].open());
        div().id(self.rows[ix].id.clone()).group("row").cursor_pointer().on_click(move |_, _, cx| {
            let _ = page.update(cx, |_, cx| cx.emit(open.clone()));
        })
    }

    fn render_td(&mut self, row_ix: usize, ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let row = &self.rows[row_ix];
        let Some(place) = self.shown.get(ix) else {
            let (table, id) = (cx.entity().downgrade(), row.id.clone());
            // A press here doesn't reach the row, so using the buttons doesn't also open it.
            return h_flex()
                .size_full()
                .justify_end()
                .gap(px(6.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div().invisible().group_hover("row", |s| s.visible()).child(
                        Button::new(SharedString::from(format!("{id}-more")))
                            .ghost()
                            .small()
                            .icon(ui::icon(IconName::Ellipsis))
                            .tooltip("More")
                            .accessibility_label(format!("More for {}", row.name()))
                            .dropdown_menu(move |m, _, cx| {
                                let found = table.upgrade().and_then(|t| {
                                    let grid = t.read(cx).delegate();
                                    let row = grid.rows.iter().find(|r| r.id == id)?;
                                    Some((row.item.clone(), grid.state.clone(), grid.navigator()))
                                });
                                match found {
                                    Some((item, state, nav)) => item_menu(&item, state, nav, m),
                                    None => m,
                                }
                            }),
                    ),
                )
                .children(self.action(row, cx))
                .into_any_element();
        };
        let cell = &row.cells[*place];
        let text = marked(cell.text.clone(), &self.words);
        // The end of an image's name says more than the registry it starts with.
        let image = columns(self.section)[*place].key == if self.section == Section::Images { "name" } else { "image" };
        let cut = |d: Div| if image { d.overflow_hidden().whitespace_nowrap().text_ellipsis_start() } else { d.truncate() };
        if *place > 0 {
            return h_flex().size_full().child(cut(div().min_w_0()).text_color(cell.color.unwrap_or_else(Palette::text2)).child(text)).into_any_element();
        }
        h_flex()
            .size_full()
            .gap(px(10.))
            .when_some(match &row.item { Item::Container(c) => Some(c), _ => None }, |d, c| d.child(ui::container_dot(c)))
            .child(cut(div().min_w_0()).font_weight(FontWeight::SEMIBOLD).child(text))
            .when_some(row.note, |d, note| d.child(ui::muted(note).flex_none()))
            .into_any_element()
    }

    fn cell_label(&self, row_ix: usize, ix: usize, _: &App) -> Option<SharedString> {
        Some(self.rows.get(row_ix)?.cells[*self.shown.get(ix)?].text.clone())
    }

    fn row_key(&self, ix: usize, _: &App) -> Option<SelectionKey> {
        self.rows.get(ix).map(|r| r.id.clone().into())
    }

    fn context_menu(&mut self, ix: usize, menu: PopupMenu, _: &mut Window, _: &mut Context<TableState<Self>>) -> PopupMenu {
        match self.rows.get(ix) {
            Some(row) => item_menu(&row.item, self.state.clone(), self.navigator(), menu),
            None => menu,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Order, columns, compare, next_sort};
    use crate::nav::Section;

    #[test]
    fn a_header_goes_through_both_directions_then_none() {
        let find = |section, key: &str| columns(section).iter().find(|c| c.key == key).unwrap();
        let name = find(Section::Containers, "name");
        let first = next_sort(name, None).unwrap();
        assert!(!first.descending);
        let second = next_sort(name, Some(&first)).unwrap();
        assert!(second.descending);
        assert_eq!(next_sort(name, Some(&second)), None);
        // Sizes start with the biggest, whatever was sorted by before.
        let size = find(Section::Images, "size");
        assert!(next_sort(size, Some(&second)).unwrap().descending);
    }

    #[test]
    fn nothing_comes_last_in_either_direction() {
        let sorted = |descending| {
            let mut v = vec![Order::Missing, Order::Number(2), Order::Number(10), Order::Number(1)];
            v.sort_by(|a, b| compare(a, b, descending));
            v
        };
        assert_eq!(sorted(false), [Order::Number(1), Order::Number(2), Order::Number(10), Order::Missing]);
        assert_eq!(sorted(true), [Order::Number(10), Order::Number(2), Order::Number(1), Order::Missing]);
    }

    #[test]
    fn every_list_starts_with_the_name_and_has_no_key_twice() {
        for section in Section::ALL {
            let keys: Vec<_> = columns(section).iter().map(|c| c.key).collect();
            assert_eq!(keys[0], "name");
            assert_eq!(keys.iter().collect::<std::collections::HashSet<_>>().len(), keys.len());
        }
    }
}
