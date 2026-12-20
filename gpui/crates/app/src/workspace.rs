//! The window: title bar, icon rail, explorer, tabs and status bar around the open screen.

use std::collections::{HashMap, HashSet};

use containerui_core::hub::EngineStatus;
use containerui_core::util::format_size;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{Disableable as _, Sizable as _, TitleBar, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::nav::{Nav, RunPrefill, Section};
use crate::state::{AppState, Lists, Notice, Tone};
use crate::theme::Palette;
use crate::ui;
use crate::views::container::ContainerPage;
use crate::views::containers::{ContainersView, STANDALONE, groups};
use crate::views::images::ImagesView;
use crate::views::networks::NetworksView;
use crate::views::run::RunView;
use crate::views::settings::SettingsView;
use crate::views::volumes::VolumesView;

actions!(containerui, [FocusSearch, CloseTab, GoBack, GoForward, Reload]);

/// A shortcut with the platform's command key: Cmd on macOS, Ctrl elsewhere.
#[macro_export]
macro_rules! cmd {
    ($key:literal) => {
        if cfg!(target_os = "macos") { concat!("cmd-", $key) } else { concat!("ctrl-", $key) }
    };
}

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(crate::cmd!("k"), FocusSearch, None),
        KeyBinding::new(crate::cmd!("w"), CloseTab, None),
        KeyBinding::new("alt-left", GoBack, None),
        KeyBinding::new("alt-right", GoForward, None),
        KeyBinding::new("f5", Reload, None),
        KeyBinding::new(crate::cmd!("r"), Reload, None),
    ]);
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TabKey {
    Section(Section),
    Container(String),
    Run,
}

struct SearchHit {
    icon: IconName,
    title: String,
    detail: String,
    nav: Nav,
}

pub struct Workspace {
    state: Entity<AppState>,
    section: Section,
    tabs: Vec<TabKey>,
    active: usize,
    back: Vec<TabKey>,
    forward: Vec<TabKey>,
    containers: Entity<ContainersView>,
    images: Entity<ImagesView>,
    volumes: Entity<VolumesView>,
    networks: Entity<NetworksView>,
    settings: Entity<SettingsView>,
    pages: HashMap<String, Entity<ContainerPage>>,
    run: Option<Entity<RunView>>,
    search: Entity<InputState>,
    search_focused: bool,
    search_ix: usize,
    filter: Entity<InputState>,
    collapsed: HashSet<String>,
    show_projects: bool,
    show_removed: bool,
    focus: FocusHandle,
    _subs: Vec<Subscription>,
}

impl Workspace {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let containers = cx.new(|cx| ContainersView::new(state.clone(), window, cx));
        let images = cx.new(|cx| ImagesView::new(state.clone(), window, cx));
        let volumes = cx.new(|cx| VolumesView::new(state.clone(), window, cx));
        let networks = cx.new(|cx| NetworksView::new(state.clone(), window, cx));
        let settings = cx.new(|cx| SettingsView::new(state.clone(), window, cx));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search containers, images, volumes…"));
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter"));

        let mut subs = vec![
            cx.observe(&state, |_, _, cx| cx.notify()),
            cx.subscribe_in(&state, window, |_, _, notice: &Notice, window, cx| {
                let note = match notice.tone {
                    Tone::Success => Notification::success(notice.message.clone()),
                    Tone::Warning => Notification::warning(notice.message.clone()),
                    Tone::Error => Notification::error(notice.message.clone()),
                };
                let note = if notice.system { note.title("ContainerUI").in_app_and_system() } else { note };
                window.push_notification(note, cx);
            }),
            cx.subscribe_in(&search, window, |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    this.search_ix = 0;
                    cx.notify();
                }
                InputEvent::Focus => {
                    this.search_focused = true;
                    cx.notify();
                }
                InputEvent::Blur => {
                    this.search_focused = false;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    let hits = this.search_hits(cx);
                    if let Some(hit) = hits.into_iter().nth(this.search_ix) {
                        this.search.update(cx, |s, cx| s.set_value("", window, cx));
                        window.focus(&this.focus, cx);
                        this.navigate(hit.nav, window, cx);
                    }
                }
            }),
            cx.subscribe(&filter, |this, _, ev: &InputEvent, cx| {
                if let InputEvent::Change = ev {
                    let q = this.filter.read(cx).value().to_string();
                    this.containers.update(cx, |v, cx| v.set_query(q, cx));
                    cx.notify();
                }
            }),
        ];
        subs.push(cx.subscribe_in(&containers, window, |this, _, nav: &Nav, w, cx| this.navigate(nav.clone(), w, cx)));
        subs.push(cx.subscribe_in(&images, window, |this, _, nav: &Nav, w, cx| this.navigate(nav.clone(), w, cx)));
        subs.push(cx.subscribe_in(&volumes, window, |this, _, nav: &Nav, w, cx| this.navigate(nav.clone(), w, cx)));
        subs.push(cx.subscribe_in(&networks, window, |this, _, nav: &Nav, w, cx| this.navigate(nav.clone(), w, cx)));
        subs.push(cx.subscribe_in(&settings, window, |this, _, nav: &Nav, w, cx| this.navigate(nav.clone(), w, cx)));

        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            state,
            section: Section::Containers,
            tabs: vec![TabKey::Section(Section::Containers)],
            active: 0,
            back: vec![],
            forward: vec![],
            containers,
            images,
            volumes,
            networks,
            settings,
            pages: HashMap::new(),
            run: None,
            search,
            search_focused: false,
            search_ix: 0,
            filter,
            collapsed: HashSet::new(),
            show_projects: false,
            show_removed: false,
            focus,
            _subs: subs,
        }
    }

    // ---- Navigation ----

    pub fn navigate(&mut self, nav: Nav, window: &mut Window, cx: &mut Context<Self>) {
        match nav {
            Nav::Show(section) => self.open(TabKey::Section(section), window, cx),
            Nav::OpenContainer(id, tab) => {
                if !self.pages.contains_key(&id) {
                    let state = self.state.clone();
                    let page = cx.new(|cx| ContainerPage::new(state, id.clone(), window, cx));
                    self._subs.push(cx.subscribe_in(&page, window, |this, _, nav: &Nav, w, cx| this.navigate(nav.clone(), w, cx)));
                    self.pages.insert(id.clone(), page);
                }
                if let Some(tab) = tab {
                    self.pages[&id].update(cx, |p, cx| p.show(tab, cx));
                }
                self.open(TabKey::Container(id), window, cx);
            }
            Nav::Run(prefill) => {
                let state = self.state.clone();
                let run = cx.new(|cx| RunView::new(state, prefill, window, cx));
                self._subs.push(cx.subscribe_in(&run, window, |this, _, nav: &Nav, w, cx| this.navigate(nav.clone(), w, cx)));
                self._subs.push(cx.subscribe_in(&run, window, |this, _, _: &crate::views::run::Close, w, cx| {
                    if let Some(ix) = this.tabs.iter().position(|t| *t == TabKey::Run) {
                        this.close(ix, w, cx);
                    }
                }));
                self.run = Some(run);
                self.open(TabKey::Run, window, cx);
            }
            Nav::ShowImage(id) => {
                self.images.update(cx, |v, cx| v.select(&id, cx));
                self.open(TabKey::Section(Section::Images), window, cx);
            }
            Nav::ShowVolume(name) => {
                self.volumes.update(cx, |v, cx| v.select(&name, cx));
                self.open(TabKey::Section(Section::Volumes), window, cx);
            }
            Nav::ShowNetwork(id) => {
                self.networks.update(cx, |v, cx| v.select(&id, cx));
                self.open(TabKey::Section(Section::Networks), window, cx);
            }
        }
    }

    fn current(&self) -> Option<&TabKey> {
        self.tabs.get(self.active)
    }

    fn open(&mut self, key: TabKey, window: &mut Window, cx: &mut Context<Self>) {
        if self.current() == Some(&key) {
            return;
        }
        if let Some(cur) = self.current().cloned() {
            self.back.push(cur);
            self.back.truncate(50);
        }
        self.forward.clear();
        self.activate(key, window, cx);
    }

    /// Shows a tab, adding it after the current one when it isn't open.
    fn activate(&mut self, key: TabKey, _: &mut Window, cx: &mut Context<Self>) {
        if let TabKey::Section(s) = &key {
            self.section = *s;
        } else if let TabKey::Container(_) = &key {
            self.section = Section::Containers;
        }
        match self.tabs.iter().position(|t| *t == key) {
            Some(ix) => self.active = ix,
            None => {
                let at = (self.active + 1).min(self.tabs.len());
                self.tabs.insert(at, key);
                self.active = at;
            }
        }
        cx.notify();
    }

    fn close(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix == 0 || ix >= self.tabs.len() {
            return;
        }
        let key = self.tabs.remove(ix);
        match &key {
            TabKey::Container(id) => {
                self.pages.remove(id);
            }
            TabKey::Run => self.run = None,
            _ => {}
        }
        self.back.retain(|k| *k != key);
        self.forward.retain(|k| *k != key);
        // Closing the open tab shows its right-hand neighbour, or the left one when it was last.
        if self.active > ix {
            self.active -= 1;
        } else if self.active == ix {
            self.active = ix.min(self.tabs.len() - 1);
        }
        if let Some(k) = self.current().cloned() {
            self.activate(k, window, cx);
        }
        cx.notify();
    }

    fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(k) = self.back.pop() {
            if let Some(cur) = self.current().cloned() {
                self.forward.push(cur);
            }
            self.activate(k, window, cx);
        }
    }

    fn go_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(k) = self.forward.pop() {
            if let Some(cur) = self.current().cloned() {
                self.back.push(cur);
            }
            self.activate(k, window, cx);
        }
    }

    fn show_section(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        self.open(TabKey::Section(section), window, cx);
    }

    // ---- Search ----

    fn search_hits(&self, cx: &App) -> Vec<SearchHit> {
        let q = self.search.read(cx).value().trim().to_lowercase();
        if q.is_empty() {
            return vec![];
        }
        let s = self.state.read(cx);
        let mut hits = vec![];
        for c in s.containers.iter().filter(|c| c.name.to_lowercase().contains(&q) || c.image.to_lowercase().contains(&q)) {
            hits.push(SearchHit { icon: IconName::Box, title: c.name.clone(), detail: format!("Container · {}", c.state_label()), nav: Nav::OpenContainer(c.id.clone(), None) });
        }
        let mut seen = HashSet::new();
        for i in s.images.iter().filter(|i| i.reference().to_lowercase().contains(&q) && seen.insert(i.reference())) {
            hits.push(SearchHit { icon: IconName::Layers, title: i.reference(), detail: format!("Image · {}", format_size(i.size)), nav: Nav::ShowImage(i.id.clone()) });
        }
        for v in s.volumes.iter().filter(|v| v.name.to_lowercase().contains(&q)) {
            hits.push(SearchHit { icon: IconName::Database, title: v.name.clone(), detail: "Volume".into(), nav: Nav::ShowVolume(v.name.clone()) });
        }
        for n in s.networks.iter().filter(|n| n.name.to_lowercase().contains(&q)) {
            hits.push(SearchHit { icon: IconName::Network, title: n.name.clone(), detail: format!("Network · {}", n.driver), nav: Nav::ShowNetwork(n.id.clone()) });
        }
        hits.truncate(12);
        hits
    }

    // ---- Rendering ----

    fn render_title_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let engine = s.current_engine();
        let engine_name = engine.as_ref().map(|e| e.name.clone()).unwrap_or_else(|| "No engine".into());
        let status_color = status_color(&s.status);
        let state = self.state.clone();
        let hits = if self.search_focused { self.search_hits(cx) } else { vec![] };
        let has_query = !self.search.read(cx).value().is_empty();
        let _ = window;

        TitleBar::new().bg(Palette::chrome()).border_b_1().border_color(Palette::border()).child(
            h_flex()
                .w_full()
                .h_full()
                .pr(px(8.))
                .gap(px(6.))
                .child(
                    h_flex()
                        .gap(px(8.))
                        .pl(px(4.))
                        .child(ui::icon(IconName::Container).text_color(Palette::accent()))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child("ContainerUI")),
                )
                .child(
                    h_flex()
                        .ml(px(8.))
                        .child(
                            ui::icon_button("back", IconName::ArrowLeft, "Back")
                                .disabled(self.back.is_empty())
                                .on_click(cx.listener(|this, _, w, cx| this.go_back(w, cx))),
                        )
                        .child(
                            ui::icon_button("forward", IconName::ArrowRight, "Forward")
                                .disabled(self.forward.is_empty())
                                .on_click(cx.listener(|this, _, w, cx| this.go_forward(w, cx))),
                        ),
                )
                .child(
                    h_flex().flex_1().justify_center().child(
                        div()
                            .relative()
                            .w(px(440.))
                            .child(
                                Input::new(&self.search)
                                    .small()
                                    .aria_label("Search")
                                    .prefix(ui::icon(IconName::Search).small().text_color(Palette::muted()))
                                    .suffix(Kbd::label(if cfg!(target_os = "macos") { "⌘K" } else { "Ctrl K" }))
                                    .cleanable(true),
                            )
                            .when(self.search_focused && has_query, |d| {
                                let ix = self.search_ix;
                                d.child(deferred(
                                    v_flex()
                                        .occlude()
                                        .absolute()
                                        .top(px(30.))
                                        .left_0()
                                        .w_full()
                                        .p(px(4.))
                                        .bg(Palette::panel())
                                        .border_1()
                                        .border_color(Palette::border())
                                        .rounded(px(6.))
                                        .shadow_lg()
                                        .when(hits.is_empty(), |d| d.child(div().p(px(8.)).text_color(Palette::muted()).child("Nothing matches.")))
                                        .children(hits.into_iter().enumerate().map(|(i, hit)| {
                                            let nav = hit.nav.clone();
                                            h_flex()
                                                .id(("hit", i))
                                                .gap(px(8.))
                                                .px(px(8.))
                                                .py(px(5.))
                                                .rounded(px(4.))
                                                .cursor_pointer()
                                                .when(i == ix, |d| d.bg(Palette::selected()))
                                                .hover(|s| s.bg(Palette::hover()))
                                                .child(ui::icon(hit.icon).small().text_color(Palette::muted()))
                                                .child(div().flex_1().truncate().child(hit.title))
                                                .child(div().text_size(px(12.)).text_color(Palette::faint()).child(hit.detail))
                                                // Mouse down, so the pick lands before the input's blur hides the list.
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |this, _, w, cx| {
                                                        cx.stop_propagation();
                                                        this.search.update(cx, |s, cx| s.set_value("", w, cx));
                                                        w.focus(&this.focus, cx);
                                                        this.navigate(nav.clone(), w, cx);
                                                    }),
                                                )
                                        })),
                                ))
                            }),
                    ),
                )
                .child(
                    Button::new("engine")
                        .ghost()
                        .small()
                        .child(
                            h_flex()
                                .gap(px(6.))
                                .child(ui::dot(status_color, 8.))
                                .child(engine_name)
                                .child(ui::icon(IconName::ChevronDown).xsmall().text_color(Palette::muted())),
                        )
                        .tooltip("Choose the engine")
                        .dropdown_menu(move |menu, _, cx| engine_menu(&state, menu, cx)),
                )
                .child(ui::icon_button("refresh", IconName::RefreshCw, "Refresh").on_click(cx.listener(|this, _, _, cx| {
                    this.state.update(cx, |s, cx| s.reload(cx));
                })))
                .child(div().w(px(1.)).h(px(18.)).bg(Palette::border()))
                .child(
                    Button::new("run")
                        .primary()
                        .small()
                        .icon(ui::icon(IconName::Plus))
                        .label("Run")
                        .on_click(cx.listener(|this, _, w, cx| this.navigate(Nav::Run(RunPrefill::default()), w, cx))),
                ),
        )
    }

    fn render_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let item = |section: Section, icon: IconName, label: &'static str, cx: &mut Context<Self>| {
            let on = self.section == section;
            div()
                .id(label)
                .relative()
                .size(px(44.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(label).build(w, cx))
                .child(ui::icon(icon).text_color(if on { Palette::text() } else { Palette::faint() }))
                .when(on, |d| d.child(div().absolute().left_0().top(px(10.)).w(px(2.)).h(px(24.)).bg(Palette::accent())))
                .hover(|s| s.bg(Palette::hover()))
                .on_click(cx.listener(move |this, _, w, cx| this.show_section(section, w, cx)))
        };
        v_flex()
            .w(px(44.))
            .flex_none()
            .h_full()
            .bg(Palette::chrome())
            .border_r_1()
            .border_color(Palette::border())
            .child(item(Section::Containers, IconName::Box, "Containers", cx))
            .child(item(Section::Images, IconName::Layers, "Images", cx))
            .child(item(Section::Volumes, IconName::Database, "Volumes", cx))
            .child(item(Section::Networks, IconName::Network, "Networks", cx))
            .child(div().flex_1())
            .child(item(Section::Settings, IconName::Settings, "Settings", cx))
    }

    fn render_explorer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let title = match self.section {
            Section::Containers => "CONTAINERS",
            Section::Images => "IMAGES",
            Section::Volumes => "VOLUMES",
            Section::Networks => "NETWORKS",
            Section::Settings => "SETTINGS",
        };
        let body = match self.section {
            Section::Containers => self.explorer_containers(cx).into_any_element(),
            Section::Images => self.explorer_images(cx).into_any_element(),
            Section::Volumes => self.explorer_volumes(cx).into_any_element(),
            Section::Networks => self.explorer_networks(cx).into_any_element(),
            Section::Settings => self.explorer_settings(cx).into_any_element(),
        };
        v_flex()
            .w(px(240.))
            .flex_none()
            .h_full()
            .bg(Palette::panel())
            .border_r_1()
            .border_color(Palette::border())
            .child(
                h_flex()
                    .h(px(34.))
                    .pl(px(12.))
                    .pr(px(4.))
                    .child(ui::caps(title).flex_1())
                    .when(self.section == Section::Containers, |d| {
                        d.child(ui::icon_button("ex-run", IconName::Plus, "Run a container").xsmall().on_click(cx.listener(|this, _, w, cx| {
                            this.navigate(Nav::Run(RunPrefill::default()), w, cx)
                        })))
                        .child(ui::icon_button("ex-collapse", IconName::ListCollapse, "Collapse all").xsmall().on_click(cx.listener(|this, _, _, cx| {
                            let names: Vec<String> = groups(&this.state.read(cx).containers).into_iter().map(|g| g.0).collect();
                            if names.iter().all(|n| this.collapsed.contains(n)) {
                                this.collapsed.clear();
                            } else {
                                this.collapsed.extend(names);
                            }
                            cx.notify();
                        })))
                    })
                    .when(self.section != Section::Settings, |d| {
                        d.child(ui::icon_button("ex-refresh", IconName::RefreshCw, "Refresh").xsmall().on_click(cx.listener(|this, _, _, cx| {
                            this.state.update(cx, |s, cx| s.refresh(Lists::ALL, cx))
                        })))
                    }),
            )
            .when(self.section == Section::Containers, |d| {
                d.child(div().px(px(8.)).pb(px(6.)).child(Input::new(&self.filter).small().aria_label("Filter containers").cleanable(true)))
            })
            .child(div().id("explorer-body").flex_1().min_h_0().overflow_y_scroll().child(body))
    }

    fn explorer_containers(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let q = self.filter.read(cx).value().trim().to_lowercase();
        let selected = match self.current() {
            Some(TabKey::Container(id)) => Some(id.clone()),
            _ => None,
        };
        let mut list = v_flex().pb(px(8.));
        for (name, project, members) in groups(&s.containers) {
            let shown: Vec<_> = members.iter().filter(|c| q.is_empty() || c.name.to_lowercase().contains(&q) || c.image.to_lowercase().contains(&q)).collect();
            if shown.is_empty() {
                continue;
            }
            let running = members.iter().filter(|c| c.is_running()).count();
            let open = !self.collapsed.contains(&name);
            let key = name.clone();
            list = list.child(
                h_flex()
                    .id(SharedString::from(format!("exg-{name}")))
                    .h(px(24.))
                    .px(px(6.))
                    .gap(px(4.))
                    .cursor_pointer()
                    .hover(|s| s.bg(Palette::hover()))
                    .child(ui::icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }).xsmall().text_color(Palette::muted()))
                    .child(ui::icon(if project { IconName::Layers } else { IconName::Boxes }).xsmall().text_color(Palette::muted()))
                    .child(div().flex_1().truncate().font_weight(FontWeight::MEDIUM).child(name.clone()))
                    .child(div().text_size(px(11.)).text_color(Palette::faint()).child(format!("{running}/{}", members.len())))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.collapsed.remove(&key) {
                            this.collapsed.insert(key.clone());
                        }
                        cx.notify();
                    })),
            );
            if !open {
                continue;
            }
            for c in shown {
                let id = c.id.clone();
                let on = selected.as_deref() == Some(c.id.as_str());
                let port = c.ports.iter().find_map(|p| p.public).map(|p| p.to_string()).unwrap_or_default();
                list = list.child(
                    h_flex()
                        .id(SharedString::from(format!("exc-{}", c.id)))
                        .h(px(24.))
                        .pl(px(28.))
                        .pr(px(8.))
                        .gap(px(8.))
                        .cursor_pointer()
                        .when(on, |d| d.bg(Palette::selected()))
                        .when(!on, |d| d.hover(|s| s.bg(Palette::hover())))
                        .child(ui::dot(ui::state_color(c.state), 7.))
                        .child(div().flex_1().min_w_0().truncate().child(c.name.clone()))
                        .child(div().text_size(px(11.)).text_color(Palette::faint()).child(port))
                        .on_click(cx.listener(move |this, _, w, cx| this.navigate(Nav::OpenContainer(id.clone(), None), w, cx))),
                );
            }
        }
        if s.containers.is_empty() {
            list = list.child(div().px(px(12.)).py(px(6.)).text_color(Palette::muted()).child(if s.loaded { "No containers." } else { "Loading…" }));
        }

        // Compose projects and recently removed containers, folded away at the bottom.
        let projects: Vec<(String, usize, usize)> = groups(&s.containers)
            .into_iter()
            .filter(|g| g.0 != STANDALONE)
            .map(|(n, _, m)| (n, m.iter().filter(|c| c.is_running()).count(), m.len()))
            .collect();
        let removed = s.removed.clone();
        list.child(self.fold("projects", "COMPOSE PROJECTS", self.show_projects, projects.len(), cx, |this, cx| {
            this.show_projects = !this.show_projects;
            cx.notify();
        }))
        .when(self.show_projects, |d| {
            d.children(projects.into_iter().map(|(name, running, total)| {
                let state = self.state.clone();
                let p = name.clone();
                h_flex()
                    .h(px(24.))
                    .pl(px(20.))
                    .pr(px(4.))
                    .gap(px(8.))
                    .child(ui::dot(if running > 0 { Palette::green() } else { Palette::faint() }, 7.))
                    .child(div().flex_1().truncate().child(name.clone()))
                    .child(div().text_size(px(11.)).text_color(Palette::faint()).child(format!("{running}/{total}")))
                    .child(
                        Button::new(SharedString::from(format!("proj-{name}")))
                            .ghost()
                            .xsmall()
                            .icon(ui::icon(IconName::Ellipsis))
                            .tooltip("Project actions")
                            .dropdown_menu(move |menu, _, _| crate::views::containers::project_menu(state.clone(), p.clone(), menu)),
                    )
            }))
        })
        .child(self.fold("removed", "RECENTLY REMOVED", self.show_removed, removed.len(), cx, |this, cx| {
            this.show_removed = !this.show_removed;
            cx.notify();
        }))
        .when(self.show_removed, |d| {
            d.when(removed.is_empty(), |d| d.child(div().pl(px(20.)).py(px(4.)).text_color(Palette::faint()).child("Nothing removed yet.")))
                .children(removed.into_iter().enumerate().map(|(i, (name, image))| {
                    let prefill = RunPrefill { image: Some(image.clone()), name: Some(name.clone()) };
                    h_flex()
                        .id(("removed", i))
                        .h(px(24.))
                        .pl(px(20.))
                        .pr(px(8.))
                        .gap(px(8.))
                        .cursor_pointer()
                        .hover(|s| s.bg(Palette::hover()))
                        .tooltip(|w, cx| gpui_kit::component::tooltip::Tooltip::new("Run it again").build(w, cx))
                        .child(ui::icon(IconName::RotateCcw).xsmall().text_color(Palette::faint()))
                        .child(div().flex_1().truncate().text_color(Palette::muted()).child(name))
                        .child(div().text_size(px(11.)).text_color(Palette::faint()).truncate().max_w(px(90.)).child(image))
                        .on_click(cx.listener(move |this, _, w, cx| this.navigate(Nav::Run(prefill.clone()), w, cx)))
                }))
        })
    }

    fn fold(
        &self,
        id: &'static str,
        title: &'static str,
        open: bool,
        count: usize,
        cx: &mut Context<Self>,
        toggle: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        h_flex()
            .id(id)
            .mt(px(6.))
            .h(px(26.))
            .px(px(6.))
            .gap(px(4.))
            .border_t_1()
            .border_color(Palette::divider())
            .cursor_pointer()
            .hover(|s| s.bg(Palette::hover()))
            .child(ui::icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }).xsmall().text_color(Palette::muted()))
            .child(ui::caps(title).flex_1())
            .child(div().text_size(px(11.)).text_color(Palette::faint()).child(count.to_string()))
            .on_click(cx.listener(move |this, _, _, cx| toggle(this, cx)))
    }

    fn explorer_row(&self, id: SharedString, icon: IconName, title: String, detail: String, nav: Nav, cx: &mut Context<Self>) -> Stateful<Div> {
        h_flex()
            .id(id)
            .h(px(24.))
            .px(px(10.))
            .gap(px(8.))
            .cursor_pointer()
            .hover(|s| s.bg(Palette::hover()))
            .child(ui::icon(icon).xsmall().text_color(Palette::muted()))
            .child(div().flex_1().min_w_0().truncate().child(title))
            .child(div().text_size(px(11.)).text_color(Palette::faint()).child(detail))
            .on_click(cx.listener(move |this, _, w, cx| this.navigate(nav.clone(), w, cx)))
    }

    fn explorer_images(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let images = self.state.read(cx).images.clone();
        v_flex().children(images.into_iter().map(|i| {
            self.explorer_row(
                SharedString::from(format!("exi-{}-{}", i.id, i.tag)),
                IconName::Layers,
                if i.is_dangling() { i.short_id() } else { i.reference() },
                format_size(i.size),
                Nav::ShowImage(i.id.clone()),
                cx,
            )
        }))
    }

    fn explorer_volumes(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let volumes = self.state.read(cx).volumes.clone();
        v_flex().children(volumes.into_iter().map(|v| {
            self.explorer_row(
                SharedString::from(format!("exv-{}", v.name)),
                IconName::Database,
                v.name.clone(),
                v.size.map(format_size).unwrap_or_default(),
                Nav::ShowVolume(v.name.clone()),
                cx,
            )
        }))
    }

    fn explorer_networks(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let networks = self.state.read(cx).networks.clone();
        v_flex().children(networks.into_iter().map(|n| {
            self.explorer_row(
                SharedString::from(format!("exn-{}", n.id)),
                IconName::Network,
                n.name.clone(),
                n.driver.clone(),
                Nav::ShowNetwork(n.id.clone()),
                cx,
            )
        }))
    }

    fn explorer_settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let item = |id: &'static str, icon: IconName, label: &'static str, cx: &mut Context<Self>| {
            h_flex()
                .id(id)
                .h(px(26.))
                .px(px(10.))
                .gap(px(8.))
                .cursor_pointer()
                .hover(|s| s.bg(Palette::hover()))
                .child(ui::icon(icon).xsmall().text_color(Palette::muted()))
                .child(label)
                .on_click(cx.listener(move |this, _, w, cx| {
                    this.settings.update(cx, |v, cx| v.scroll_to(id, cx));
                    this.show_section(Section::Settings, w, cx);
                }))
        };
        v_flex()
            .child(item("general", IconName::SlidersHorizontal, "General", cx))
            .child(item("engines", IconName::Server, "Engines", cx))
            .child(item("terminal", IconName::SquareTerminal, "Terminal", cx))
    }

    fn tab_label(&self, key: &TabKey, cx: &App) -> (IconName, String, Option<Hsla>) {
        match key {
            TabKey::Section(s) => match s {
                Section::Containers => (IconName::Box, "Containers".into(), None),
                Section::Images => (IconName::Layers, "Images".into(), None),
                Section::Volumes => (IconName::Database, "Volumes".into(), None),
                Section::Networks => (IconName::Network, "Networks".into(), None),
                Section::Settings => (IconName::Settings, "Settings".into(), None),
            },
            TabKey::Container(id) => {
                let s = self.state.read(cx);
                match s.container(id) {
                    Some(c) => (IconName::Box, c.name.clone(), Some(ui::state_color(c.state))),
                    None => (IconName::Box, self.pages.get(id).map(|p| p.read(cx).name()).unwrap_or_else(|| id[..12.min(id.len())].to_string()), Some(Palette::faint())),
                }
            }
            TabKey::Run => (IconName::Play, "Run container".into(), None),
        }
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs: Vec<_> = self.tabs.iter().map(|k| self.tab_label(k, cx)).collect();
        h_flex()
            .h(px(32.))
            .flex_none()
            .bg(Palette::panel())
            .border_b_1()
            .border_color(Palette::border())
            .child(
                h_flex()
                    .id("tabs")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_x_scroll()
                    .children(tabs.into_iter().enumerate().map(|(ix, (icon, label, dot))| {
                        let on = ix == self.active;
                        h_flex()
                            .id(("tab", ix))
                            .group("tab")
                            .h_full()
                            .flex_none()
                            .pl(px(12.))
                            .pr(px(if ix == 0 { 12. } else { 4. }))
                            .gap(px(6.))
                            .border_r_1()
                            .border_color(Palette::border())
                            .cursor_pointer()
                            .when(on, |d| d.bg(Palette::editor()).text_color(Palette::text()))
                            .when(!on, |d| d.text_color(Palette::muted()).hover(|s| s.bg(Palette::hover())))
                            .map(|d| match dot {
                                Some(c) => d.child(ui::dot(c, 7.)),
                                None => d.child(ui::icon(icon).xsmall()),
                            })
                            .child(label)
                            .when(ix > 0, |d| {
                                d.child(
                                    div()
                                        .id(("close", ix))
                                        .size(px(18.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(3.))
                                        .when(!on, |d| d.invisible().group_hover("tab", |s| s.visible()))
                                        .hover(|s| s.bg(Palette::selected()))
                                        .child(ui::icon(IconName::X).xsmall())
                                        .on_click(cx.listener(move |this, _, w, cx| {
                                            cx.stop_propagation();
                                            this.close(ix, w, cx);
                                        })),
                                )
                            })
                            .on_mouse_down(
                                MouseButton::Middle,
                                cx.listener(move |this, _, w, cx| this.close(ix, w, cx)),
                            )
                            .on_click(cx.listener(move |this, _, w, cx| {
                                let k = this.tabs[ix].clone();
                                this.open(k, w, cx);
                            }))
                    })),
            )
            .child(
                Button::new("tab-menu")
                    .ghost()
                    .small()
                    .icon(ui::icon(IconName::Ellipsis))
                    .tooltip("Tabs")
                    .dropdown_menu({
                        let view = cx.entity().downgrade();
                        move |menu, _, _| {
                            let (v1, v2) = (view.clone(), view.clone());
                            menu.item(PopupMenuItem::new("Close other tabs").on_click(move |_, w, cx| {
                                let _ = v1.update(cx, |this, cx| {
                                    let keep = this.active;
                                    for ix in (1..this.tabs.len()).rev() {
                                        if ix != keep {
                                            this.close(ix, w, cx);
                                        }
                                    }
                                });
                            }))
                            .item(PopupMenuItem::new("Close all tabs").on_click(move |_, w, cx| {
                                let _ = v2.update(cx, |this, cx| {
                                    for ix in (1..this.tabs.len()).rev() {
                                        this.close(ix, w, cx);
                                    }
                                });
                            }))
                        }
                    }),
            )
    }

    fn render_content(&self, cx: &mut Context<Self>) -> AnyElement {
        let s = self.state.read(cx);
        let key = self.current().cloned().unwrap_or(TabKey::Section(Section::Containers));
        let needs_engine = !matches!(key, TabKey::Section(Section::Settings));
        if needs_engine && !s.is_running() {
            return self.render_engine_gate(cx).into_any_element();
        }
        match key {
            TabKey::Section(Section::Containers) => self.containers.clone().into_any_element(),
            TabKey::Section(Section::Images) => self.images.clone().into_any_element(),
            TabKey::Section(Section::Volumes) => self.volumes.clone().into_any_element(),
            TabKey::Section(Section::Networks) => self.networks.clone().into_any_element(),
            TabKey::Section(Section::Settings) => self.settings.clone().into_any_element(),
            TabKey::Container(id) => match self.pages.get(&id) {
                Some(p) => p.clone().into_any_element(),
                None => div().into_any_element(),
            },
            TabKey::Run => match &self.run {
                Some(r) => r.clone().into_any_element(),
                None => div().into_any_element(),
            },
        }
    }

    /// What the window shows while the engine isn't running.
    fn render_engine_gate(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let name = s.current_engine().map(|e| e.name).unwrap_or_else(|| "The engine".into());
        let (title, detail, can_start, spinning) = match &s.status {
            EngineStatus::Connecting => (format!("Connecting to {name}…"), None, false, true),
            EngineStatus::Starting => (format!("Starting {name}…"), Some("This can take a minute.".to_string()), false, true),
            EngineStatus::Restarting => (format!("Restarting {name}…"), None, false, true),
            EngineStatus::Stopped(reason) => (format!("{name} isn't running"), reason.clone(), true, false),
            EngineStatus::Error(e) => (format!("Couldn't reach {name}"), Some(e.clone()), true, false),
            EngineStatus::Running => (String::new(), None, false, false),
        };
        v_flex()
            .size_full()
            .bg(Palette::editor())
            .items_center()
            .justify_center()
            .gap(px(10.))
            .child(ui::icon(IconName::Container).size(px(36.)).text_color(Palette::faint()))
            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(title))
            .when_some(detail, |d, t| d.child(div().max_w(px(520.)).text_center().text_color(Palette::muted()).child(t)))
            .child(
                h_flex()
                    .mt(px(6.))
                    .gap(px(8.))
                    .when(can_start, |d| {
                        d.child(Button::new("gate-start").primary().icon(ui::icon(IconName::Play)).label(format!("Start {name}")).on_click(cx.listener(
                            |this, _, _, cx| this.state.update(cx, |s, cx| s.start_engine(cx)),
                        )))
                    })
                    .when(spinning, |d| d.child(Button::new("gate-wait").ghost().loading(true).label("Waiting")))
                    .child(Button::new("gate-retry").outline().label("Try again").on_click(cx.listener(|this, _, _, cx| {
                        this.state.update(cx, |s, cx| s.reload(cx))
                    })))
                    .child(Button::new("gate-settings").ghost().label("Engine settings").on_click(cx.listener(|this, _, w, cx| {
                        this.settings.update(cx, |v, cx| v.scroll_to("engines", cx));
                        this.show_section(Section::Settings, w, cx);
                    }))),
            )
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let engine = s.current_engine().map(|e| e.name).unwrap_or_default();
        let version = s.info.as_ref().map(|i| format!(" · {}", i.version)).unwrap_or_default();
        let cpu: f64 = s.usage.values().map(|u| u.cpu_percent).sum();
        let mem: u64 = s.usage.values().map(|u| u.memory).sum();
        let total = s.info.as_ref().map(|i| i.memory).unwrap_or(0);
        let unread = s.unread;
        let activity = s.activity.clone();
        let state = self.state.clone();
        let busy = !s.busy.is_empty();
        h_flex()
            .h(px(26.))
            .flex_none()
            .px(px(10.))
            .gap(px(16.))
            .bg(Palette::chrome())
            .border_t_1()
            .border_color(Palette::border())
            .text_size(px(12.))
            .text_color(Palette::muted())
            .child(h_flex().gap(px(6.)).child(ui::dot(status_color(&s.status), 7.)).child(format!("{engine}{version}")))
            .when(s.is_running(), |d| {
                d.child(format!("{} running · {} containers", s.running_count(), s.containers.len()))
                    .child(format!("{} images", format_size(s.images_size())))
            })
            .when(busy, |d| d.child(h_flex().gap(px(4.)).child(ui::icon(IconName::LoaderCircle).xsmall()).child("Working…")))
            .child(div().flex_1())
            .when(s.is_running() && !s.usage.is_empty(), |d| {
                d.child(format!("CPU {cpu:.1}%")).child(if total > 0 {
                    format!("Memory {} / {}", format_size(mem as i64), format_size(total))
                } else {
                    format!("Memory {}", format_size(mem as i64))
                })
            })
            .child(
                Popover::new("activity")
                    .anchor(Anchor::BottomRight)
                    .trigger(
                        Button::new("bell")
                            .ghost()
                            .xsmall()
                            .icon(ui::icon(if unread > 0 { IconName::BellDot } else { IconName::Bell }))
                            .tooltip("Activity")
                            .accessibility_label(if unread > 0 { format!("Activity, {unread} new") } else { "Activity".into() }),
                    )
                    .on_open_change(move |open, _, cx| {
                        if *open {
                            state.update(cx, |s, cx| s.mark_read(cx));
                        }
                    })
                    .content(move |_, _, _| {
                        v_flex()
                            .w(px(380.))
                            .max_h(px(420.))
                            .gap(px(2.))
                            .child(ui::caps("ACTIVITY").pb(px(6.)))
                            .when(activity.is_empty(), |d| d.child(div().py(px(8.)).text_color(Palette::muted()).child("Nothing yet.")))
                            .children(activity.iter().take(30).map(|a| {
                                let color = match a.tone {
                                    Tone::Error => Palette::red(),
                                    Tone::Warning => Palette::yellow(),
                                    Tone::Success => Palette::green(),
                                };
                                h_flex()
                                    .items_start()
                                    .gap(px(8.))
                                    .py(px(4.))
                                    .child(div().pt(px(5.)).child(ui::dot(color, 7.)))
                                    .child(div().flex_1().child(a.message.clone()))
                                    .child(div().text_size(px(11.)).text_color(Palette::faint()).child(a.at.format("%H:%M").to_string()))
                            }))
                    }),
            )
    }
}

fn status_color(status: &EngineStatus) -> Hsla {
    match status {
        EngineStatus::Running => Palette::green(),
        EngineStatus::Connecting | EngineStatus::Starting | EngineStatus::Restarting => Palette::yellow(),
        EngineStatus::Stopped(_) => Palette::faint(),
        EngineStatus::Error(_) => Palette::red(),
    }
}

fn engine_menu(state: &Entity<AppState>, mut menu: PopupMenu, cx: &mut App) -> PopupMenu {
    let s = state.read(cx);
    let current = s.current_engine().map(|e| e.id).unwrap_or_default();
    let engines: Vec<_> = s.settings.enabled_engines().cloned().collect();
    let reachable = s.reachable.clone();
    let running = s.is_running();
    let name = s.current_engine().map(|e| e.name).unwrap_or_default();
    menu = menu.label("Engines");
    for e in engines {
        let on = e.id == current;
        let detail = if on {
            if running { "running" } else { "not running" }
        } else {
            match reachable.get(&e.id) {
                Some(true) => "running",
                Some(false) => "not running",
                None => "",
            }
        };
        let label = if detail.is_empty() { e.name.clone() } else { format!("{} — {detail}", e.name) };
        let st = state.clone();
        let id = e.id.clone();
        menu = menu.item(PopupMenuItem::new(label).checked(on).on_click(move |_, _, cx| st.update(cx, |s, cx| s.select_engine(&id, cx))));
    }
    let (s1, s2) = (state.clone(), state.clone());
    menu.separator()
        .item(
            PopupMenuItem::new(format!("Start {name}"))
                .icon(ui::icon(IconName::Play))
                .disabled(running)
                .on_click(move |_, _, cx| s1.update(cx, |s, cx| s.start_engine(cx))),
        )
        .item(PopupMenuItem::new(format!("Restart {name}")).icon(ui::icon(IconName::RotateCw)).on_click(move |_, _, cx| s2.update(cx, |s, cx| s.restart_engine(cx))))
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Keep the open tab's container page in step with the selection in the explorer.
        if let Some(TabKey::Container(id)) = self.current() {
            let id = id.clone();
            self.containers.update(cx, |v, cx| v.select(&id, cx));
        }
        v_flex()
            .id("workspace")
            .track_focus(&self.focus)
            .key_context("Workspace")
            .size_full()
            .bg(Palette::editor())
            .text_color(Palette::text())
            .on_action(cx.listener(|this, _: &FocusSearch, w, cx| this.search.update(cx, |s, cx| s.focus(w, cx))))
            .on_action(cx.listener(|this, _: &CloseTab, w, cx| {
                let ix = this.active;
                this.close(ix, w, cx);
            }))
            .on_action(cx.listener(|this, _: &GoBack, w, cx| this.go_back(w, cx)))
            .on_action(cx.listener(|this, _: &GoForward, w, cx| this.go_forward(w, cx)))
            .on_action(cx.listener(|this, _: &Reload, _, cx| this.state.update(cx, |s, cx| s.reload(cx))))
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, w, cx| {
                if !this.search_focused {
                    return;
                }
                let n = this.search_hits(cx).len();
                match ev.keystroke.key.as_str() {
                    "down" if n > 0 => {
                        this.search_ix = (this.search_ix + 1) % n;
                        cx.stop_propagation();
                        cx.notify();
                    }
                    "up" if n > 0 => {
                        this.search_ix = (this.search_ix + n - 1) % n;
                        cx.stop_propagation();
                        cx.notify();
                    }
                    "escape" => {
                        this.search.update(cx, |s, cx| s.set_value("", w, cx));
                        w.focus(&this.focus, cx);
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }))
            .child(self.render_title_bar(window, cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(self.render_rail(cx))
                    .child(self.render_explorer(cx))
                    .child(v_flex().flex_1().min_w_0().h_full().child(self.render_tabs(cx)).child(div().flex_1().min_h_0().child(self.render_content(cx)))),
            )
            .child(self.render_status_bar(cx))
    }
}
