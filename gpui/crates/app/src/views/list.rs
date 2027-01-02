//! The four lists: containers, images, volumes and networks, from every engine or from one.

use containerui_core::hub::EngineStatus;
use containerui_core::model::Container;
use containerui_core::settings::ListLayout;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::table::{DataTable, TableEvent, TableState};
use gpui_kit::component::{Sizable as _, Size, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::nav::{Nav, RunPrefill, Section};
use crate::search::{matches, words};
use crate::state::AppState;
use crate::theme::Palette;
use crate::ui;
use crate::views::grid::{About, Col, Contents, Grid, Item, ROW_HEIGHT, Row, columns, is_shown, next_sort, sort};
use crate::views::{images, networks, volumes};

pub struct ListPage {
    state: Entity<AppState>,
    section: Section,
    /// Only this engine's, by its ID.
    engine: Option<String>,
    find: Entity<InputState>,
    table: Entity<TableState<Grid>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Nav> for ListPage {}

impl ListPage {
    pub fn new(state: Entity<AppState>, section: Section, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let find = cx.new(|cx| {
            InputState::new(window, cx).placeholder(match section {
                Section::Containers => "Find a container",
                Section::Images => "Find an image",
                Section::Volumes => "Find a volume",
                Section::Networks => "Find a network",
            })
        });
        let layout = state.read(cx).settings.lists.get(&list_name(section)).cloned().unwrap_or_default();
        let grid = Grid { page: cx.entity().downgrade(), state: state.clone(), section, layout, shown: vec![], rows: vec![], words: vec![] };
        // Columns keep their order, and a click on a header sorts instead of selecting the column.
        let table = cx.new(|cx| TableState::new(grid, window, cx).col_movable(false).col_selectable(false).loop_selection(false));
        let subs = vec![
            cx.observe(&state, |this, _, cx| this.fill(cx)),
            cx.subscribe(&find, |this, _, ev: &InputEvent, cx| {
                if let InputEvent::Change = ev {
                    this.fill(cx);
                }
            }),
            cx.subscribe(&table, |this, table, ev: &TableEvent, cx| {
                if let TableEvent::ColumnWidthsChanged(widths) = ev {
                    table.update(cx, |t, _| t.delegate_mut().take_widths(widths));
                    this.save_layout(cx);
                }
            }),
        ];
        let mut this = Self { state, section, engine: None, find, table, _subs: subs };
        this.fill(cx);
        this
    }

    pub fn show_engine(&mut self, engine: Option<String>, cx: &mut Context<Self>) {
        self.engine = engine;
        self.fill(cx);
    }

    pub fn focus_find(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.find.update(cx, |f, cx| f.focus(window, cx));
    }

    fn shows(&self, engine: &str) -> bool {
        self.engine.as_deref().is_none_or(|e| e == engine)
    }

    fn contents(&self, cx: &App) -> Contents {
        let s = self.state.read(cx);
        Contents {
            several_engines: self.engine.is_none() && s.usable_engines().len() > 1,
            projects: s.containers.iter().any(|c| self.shows(&c.engine) && c.compose_project().is_some()),
        }
    }

    /// Puts what the engines have now in the table: what matches the search, in the order asked for.
    fn fill(&mut self, cx: &mut Context<Self>) {
        let (section, contents, words) = (self.section, self.contents(cx), words(&self.find.read(cx).value()));
        let layout = self.table.read(cx).delegate().layout.clone();
        let shown: Vec<usize> = columns(section).iter().enumerate().filter(|(_, c)| is_shown(c, &layout, contents)).map(|(ix, _)| ix).collect();
        let s = self.state.read(cx);
        let about = |engine: &str, used_by: Vec<&Container>| About { engine: s.engine_name(engine), used_by: used_by.iter().map(|c| c.name.clone()).collect() };
        let mut rows: Vec<Row> = match section {
            Section::Containers => s.containers.iter().filter(|c| self.shows(&c.engine)).map(|c| Row::new(section, Item::Container(c.clone()), about(&c.engine, vec![]))).collect(),
            Section::Images => {
                s.images.iter().filter(|i| self.shows(&i.engine)).map(|i| Row::new(section, Item::Image(i.clone()), about(&i.engine, s.containers_using_image(&i.key())))).collect()
            }
            Section::Volumes => s
                .volumes
                .iter()
                .filter(|v| self.shows(&v.engine))
                .map(|v| Row::new(section, Item::Volume(v.clone()), about(&v.engine, volumes::users(&s.containers, &v.key()))))
                .collect(),
            Section::Networks => s.networks.iter().filter(|n| self.shows(&n.engine)).map(|n| Row::new(section, Item::Network(n.clone()), about(&n.engine, vec![]))).collect(),
        };
        if !words.is_empty() {
            rows.retain(|r| matches(&words, &r.searchable(&shown)));
        }
        sort(&mut rows, section, layout.sort.as_ref());
        self.table.update(cx, |table, cx| {
            let grid = table.delegate_mut();
            // A refresh lays the columns out again, which would undo a drag that is going on.
            let same = grid.shown == shown && grid.rows.len() == rows.len() && grid.rows.iter().zip(&rows).all(|(a, b)| a.id == b.id);
            (grid.shown, grid.rows, grid.words) = (shown, rows, words);
            if same { cx.notify() } else { table.refresh(cx) }
        });
        cx.notify();
    }

    fn save_layout(&mut self, cx: &mut Context<Self>) {
        let layout = self.table.read(cx).delegate().layout.clone();
        self.state.update(cx, |s, cx| s.save_layout(&list_name(self.section), layout, cx));
    }

    fn arrange(&mut self, change: impl FnOnce(&mut ListLayout), cx: &mut Context<Self>) {
        self.table.update(cx, |t, _| change(&mut t.delegate_mut().layout));
        self.save_layout(cx);
        self.fill(cx);
        // The columns look different even when the rows stay as they are.
        self.table.update(cx, |t, cx| t.refresh(cx));
    }

    /// A click on a column's header.
    pub fn sort_by(&mut self, col: &'static Col, cx: &mut Context<Self>) {
        self.arrange(|l| l.sort = next_sort(col, l.sort.as_ref()), cx);
    }

    /// The button that shows and hides columns.
    fn columns_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (view, contents) = (cx.entity().downgrade(), self.contents(cx));
        let (section, table) = (self.section, self.table.clone());
        Button::new("columns").outline().label("Columns").dropdown_caret(true).dropdown_menu(move |mut menu, _, cx| {
            let layout = table.read(cx).delegate().layout.clone();
            // The name always shows, so it isn't offered.
            for c in columns(section).iter().skip(1) {
                let (view, on) = (view.clone(), is_shown(c, &layout, contents));
                menu = menu.item(PopupMenuItem::new(c.name).checked(on).on_click(move |_, _, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.arrange(
                            |l| {
                                l.shown.insert(c.key.into(), !on);
                                // Sorting by something that can't be seen would only puzzle.
                                if on && l.sort.as_ref().is_some_and(|s| s.column == c.key) {
                                    l.sort = None;
                                }
                            },
                            cx,
                        )
                    });
                }));
            }
            let view = view.clone();
            menu.separator().item(PopupMenuItem::new("Reset columns").disabled(layout == ListLayout::default()).on_click(move |_, _, cx| {
                let _ = view.update(cx, |this, cx| this.arrange(|l| *l = ListLayout::default(), cx));
            }))
        })
    }

    fn header(&self, cx: &mut Context<Self>) -> Div {
        let title = match &self.engine {
            Some(e) => format!("{} on {}", self.section.label(), self.state.read(cx).engine_name(e)),
            None => self.section.label().to_string(),
        };
        let (label, icon) = match self.section {
            Section::Containers => ("Run", IconName::Plus),
            Section::Images => ("Download", IconName::Download),
            Section::Volumes | Section::Networks => ("Create", IconName::Plus),
        };
        h_flex()
            .flex_none()
            .gap(px(10.))
            .pb(px(10.))
            .child(div().flex_1().min_w_0().child(ui::title(title)))
            .child(div().w(px(220.)).flex_none().child(Input::new(&self.find).aria_label("Find").cleanable(true)))
            .child(self.columns_button(cx))
            .child(Button::new("list-new").primary().icon(ui::icon(icon)).label(label).on_click(cx.listener(|this, _, w, cx| {
                let engine = this.engine.clone();
                match this.section {
                    Section::Containers => cx.emit(Nav::Run(RunPrefill { engine, ..Default::default() })),
                    Section::Images => images::open_pull(&this.state, engine, w, cx),
                    Section::Volumes => volumes::open_create(&this.state, engine, w, cx),
                    Section::Networks => networks::open_create(&this.state, engine, w, cx),
                }
            })))
    }

    /// What to say in place of an empty list, with a way on from there.
    fn nothing(&self, searching: bool, cx: &mut Context<Self>) -> Div {
        let what = self.section.label().to_lowercase();
        let s = self.state.read(cx);
        let engines: Vec<_> = s.usable_engines().into_iter().filter(|e| self.shows(&e.id)).collect();
        if engines.is_empty() {
            return ui::empty("No engine is turned on", Some("Add Docker, Podman or another engine to see what it runs.".into()))
                .child(Button::new("gate-engines").outline().mt(px(8.)).label("Engines").on_click(cx.listener(|_, _, _, cx| cx.emit(Nav::Engines(None)))));
        }
        if !engines.iter().any(|e| s.is_running(&e.id)) {
            if engines.iter().any(|e| s.engine(&e.id).status.is_busy()) {
                let starting = engines.iter().find(|e| matches!(s.engine(&e.id).status, EngineStatus::Starting | EngineStatus::Restarting));
                return match starting {
                    Some(e) => ui::empty(format!("Starting {}…", e.name), Some("This can take a minute.".into())),
                    None => ui::empty("Connecting…", None),
                };
            }
            // The one to offer: the engine that is shown, or the one for new containers.
            let offer = s.settings.engine_for_new().filter(|e| self.shows(&e.id)).cloned().unwrap_or_else(|| engines[0].clone());
            let why = match s.engine(&offer.id).status {
                EngineStatus::Stopped(why) => why,
                EngineStatus::Error(e) => Some(e),
                _ => None,
            };
            let title = if engines.len() == 1 { format!("{} isn't running", offer.name) } else { "No engine is running".into() };
            let id = offer.id;
            return ui::empty(title, why.map(Into::into)).child(Button::new("gate-start").primary().mt(px(8.)).label(format!("Start {}", offer.name)).on_click(cx.listener(
                move |this, _, _, cx| this.state.update(cx, |s, cx| s.start_engine(&id, cx)),
            )));
        }
        if s.is_loading(self.engine.as_deref()) {
            return ui::empty("Loading…", None);
        }
        if searching {
            return ui::empty(format!("No {what} match"), None);
        }
        let hint = match self.section {
            Section::Containers => Some("Run one from any image."),
            Section::Images => Some("They show up here once you download or run one."),
            _ => None,
        };
        ui::empty(format!("No {what} yet"), hint.map(Into::into))
    }
}

impl Render for ListPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let problems: Vec<String> = {
            let s = self.state.read(cx);
            s.usable_engines()
                .into_iter()
                .filter(|e| self.shows(&e.id))
                .filter_map(|e| s.engine(&e.id).load_error.map(|why| format!("Couldn't read everything on {}: {why}", e.name)))
                .collect()
        };
        let empty = self.table.read(cx).delegate().rows.is_empty();
        let searching = !self.find.read(cx).value().trim().is_empty();
        v_flex()
            .size_full()
            .bg(Palette::editor())
            .px(px(32.))
            .pt(px(26.))
            .pb(px(24.))
            .child(self.header(cx))
            .children(problems.into_iter().map(|p| div().flex_none().pb(px(8.)).text_color(Palette::red_text()).child(p)))
            .when(empty, |d| d.child(self.nothing(searching, cx)))
            .when(!empty, |d| {
                d.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        // The table moves the selection with the arrow keys. Enter opens it.
                        .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                            let table = this.table.read(cx);
                            if ev.keystroke.key == "enter"
                                && table.focus_handle(cx).is_focused(window)
                                && let Some(row) = table.selected_row().and_then(|ix| table.delegate().rows.get(ix))
                            {
                                cx.emit(row.open());
                            }
                        }))
                        .child(DataTable::new(&self.table).with_size(Size::Size(px(ROW_HEIGHT))).header_row_height(px(36.)).accessibility_label(self.section.label())),
                )
            })
    }
}

/// What settings remember a list by.
fn list_name(section: Section) -> String {
    section.label().to_lowercase()
}
