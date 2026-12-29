//! The window: title bar, icon rail, explorer, tabs and status bar around the open screen.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use containerui_core::hub::EngineStatus;
use containerui_core::util::format_size;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::popover::Popover;
use gpui_kit::base::{ResizeHandleContext, ResizeHandleState};
use gpui_kit::component::resizable::{HandleEdge, resize_handle};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{Disableable as _, Icon, InteractiveElementExt as _, Sizable as _, TitleBar, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::nav::{Nav, Navigate, RunPrefill, Section};
use crate::state::{AppState, Job, JobState, Lists, Notice, Tone};
use crate::theme::Palette;
use crate::assets;
use crate::ui;
use crate::views::container::ContainerPage;
use crate::views::containers::{self, Filter, groups};
use crate::views::engine::{self, EnginePage};
use crate::views::images::{self, ImagePage};
use crate::views::networks::{self, NetworkPage};
use crate::views::run::RunView;
use crate::views::settings::{self, SettingsView};
use crate::views::volumes::{self, VolumePage};

actions!(containerui, [FocusSearch, CloseTab, GoBack, GoForward, Reload, ToggleExplorer]);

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
        KeyBinding::new(crate::cmd!("b"), ToggleExplorer, None),
    ]);
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TabKey {
    Section(Section),
    Container(String),
    /// An image, by ID.
    Image(String),
    /// A volume, by name.
    Volume(String),
    /// A network, by ID.
    Network(String),
    /// An engine, by its ID in the settings.
    Engine(String),
    Run,
}

struct SearchHit {
    icon: Icon,
    title: String,
    detail: String,
    nav: Nav,
}

/// VS Code's compact activity bar: 36 px wide, an item every 28 px, 16 px icons.
const RAIL_WIDTH: f32 = 36.;
const RAIL_ITEM: f32 = 28.;
const TITLE_BAR_HEIGHT: f32 = 40.;
/// Room kept clear on each side of the search box for the title bar's own controls.
const TITLE_SIDE_RESERVE: f32 = 380.;
const EXPLORER_WIDTH: f32 = 240.;
const EXPLORER_MIN: f32 = 170.;
const EXPLORER_MAX: f32 = 600.;

/// Fills in a tree row's menu.
type RowMenu = Rc<dyn Fn(PopupMenu, &mut App) -> PopupMenu>;

/// The payload of an explorer resize drag.
#[derive(Clone)]
struct ResizeExplorer;

impl Render for ResizeExplorer {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// The explorer's right edge: the panel's own border at rest, and a full-height
/// accent line while the pointer is on it or dragging it, like VS Code's sash.
fn explorer_edge(handle: &ResizeHandleContext, _: &mut Window, _: &mut App) -> Option<AnyElement> {
    let lit = handle.state() != ResizeHandleState::Idle;
    Some(
        div()
            .flex_none()
            .w(px(1.))
            .h_full()
            // Deferred so the line paints over the tab area next to it, not under it.
            .when(lit, |d| d.child(deferred(div().w(px(4.)).h_full().ml(px(-2.)).bg(Palette::accent()))))
            .into_any_element(),
    )
}

/// The "…" a tree row shows while the pointer is on it. It covers the right end of the row, and a
/// press on it doesn't reach the row, so opening the menu doesn't also open the container.
fn row_menu_button(
    id: SharedString,
    label: String,
    menu: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
) -> Div {
    div()
        .absolute()
        .right(px(4.))
        .top_0()
        .h_full()
        .flex()
        .items_center()
        .invisible()
        .group_hover("exrow", |s| s.visible())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            Button::new(id)
                .ghost()
                .with_size(gpui_kit::component::Size::Size(px(22.)))
                .icon(ui::icon(IconName::Ellipsis))
                .tooltip("More actions")
                .accessibility_label(label)
                .dropdown_menu(menu),
        )
}

pub struct Workspace {
    state: Entity<AppState>,
    section: Section,
    tabs: Vec<TabKey>,
    active: usize,
    back: Vec<TabKey>,
    forward: Vec<TabKey>,
    settings: Entity<SettingsView>,
    pages: HashMap<String, Entity<ContainerPage>>,
    image_pages: HashMap<String, Entity<ImagePage>>,
    volume_pages: HashMap<String, Entity<VolumePage>>,
    network_pages: HashMap<String, Entity<NetworkPage>>,
    engine_pages: HashMap<String, Entity<EnginePage>>,
    run: Option<Entity<RunView>>,
    search: Entity<InputState>,
    search_focused: bool,
    search_ix: usize,
    filter: Entity<InputState>,
    collapsed: HashSet<String>,
    /// Which containers the explorer lists: all, running or stopped.
    container_filter: Filter,
    /// Width of the explorer, changed by dragging its right edge.
    explorer_width: Pixels,
    /// Whether the explorer is shown next to the activity rail.
    explorer_open: bool,
    focus: FocusHandle,
    _subs: Vec<Subscription>,
}

impl Workspace {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = cx.new(|cx| SettingsView::new(state.clone(), window, cx));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search containers, images, volumes…"));
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter"));
        let explorer_open = state.read(cx).settings.show_explorer;
        let explorer_width = px(state.read(cx).settings.explorer_width.clamp(EXPLORER_MIN, EXPLORER_MAX));

        state.update(cx, |s, _| s.window_active = window.is_window_active());
        let mut subs = vec![
            cx.observe_window_activation(window, |this, window, cx| {
                this.state.update(cx, |s, cx| {
                    s.window_active = window.is_window_active();
                    cx.notify();
                });
            }),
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
            cx.subscribe(&filter, |_, _, ev: &InputEvent, cx| {
                if let InputEvent::Change = ev {
                    cx.notify();
                }
            }),
        ];
        // Follow the system between light and dark while the setting says to.
        subs.push(cx.observe_window_appearance(window, |this, _, cx| {
            let appearance = this.state.read(cx).settings.appearance;
            if appearance == containerui_core::settings::Appearance::System {
                crate::theme::apply(appearance, cx);
            }
        }));
        subs.push(cx.subscribe_in(&settings, window, |this, _, nav: &Nav, w, cx| this.navigate(nav.clone(), w, cx)));

        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        // Once more after the first frame: otherwise the window comes up with the search box focused.
        cx.defer_in(window, |this: &mut Self, window, cx| window.focus(&this.focus, cx));
        Self {
            state,
            section: Section::Containers,
            tabs: vec![],
            active: 0,
            back: vec![],
            forward: vec![],
            settings,
            pages: HashMap::new(),
            image_pages: HashMap::new(),
            volume_pages: HashMap::new(),
            network_pages: HashMap::new(),
            engine_pages: HashMap::new(),
            run: None,
            search,
            search_focused: false,
            search_ix: 0,
            filter,
            collapsed: HashSet::new(),
            container_filter: Filter::All,
            explorer_width,
            explorer_open,
            focus,
            _subs: subs,
        }
    }

    // ---- Navigation ----

    pub fn navigate(&mut self, nav: Nav, window: &mut Window, cx: &mut Context<Self>) {
        match nav {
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
                if !self.image_pages.contains_key(&id) {
                    let page = cx.new(|cx| ImagePage::new(self.state.clone(), id.clone(), cx));
                    self._subs.push(cx.subscribe_in(&page, window, |this, _, nav: &Nav, w, cx| this.navigate(nav.clone(), w, cx)));
                    self.image_pages.insert(id.clone(), page);
                }
                self.open(TabKey::Image(id), window, cx);
            }
            Nav::ShowVolume(name) => {
                if !self.volume_pages.contains_key(&name) {
                    let page = cx.new(|cx| VolumePage::new(self.state.clone(), name.clone(), cx));
                    self._subs.push(cx.subscribe_in(&page, window, |this, _, nav: &Nav, w, cx| this.navigate(nav.clone(), w, cx)));
                    self.volume_pages.insert(name.clone(), page);
                }
                self.open(TabKey::Volume(name), window, cx);
            }
            Nav::ShowNetwork(id) => {
                if !self.network_pages.contains_key(&id) {
                    let page = cx.new(|cx| NetworkPage::new(self.state.clone(), id.clone(), cx));
                    self._subs.push(cx.subscribe_in(&page, window, |this, _, nav: &Nav, w, cx| this.navigate(nav.clone(), w, cx)));
                    self.network_pages.insert(id.clone(), page);
                }
                self.open(TabKey::Network(id), window, cx);
            }
            Nav::ShowEngine(id) => {
                if !self.engine_pages.contains_key(&id) {
                    let page = cx.new(|cx| EnginePage::new(self.state.clone(), id.clone(), window, cx));
                    self._subs.push(cx.subscribe_in(&page, window, |this, _, nav: &Nav, w, cx| this.navigate(nav.clone(), w, cx)));
                    self.engine_pages.insert(id.clone(), page);
                }
                self.open(TabKey::Engine(id), window, cx);
            }
            Nav::ShowSetting(id) => {
                self.settings.update(cx, |v, cx| v.reveal(id, cx));
                self.show_section(Section::Settings, window, cx);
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
        match &key {
            TabKey::Section(s) => self.section = *s,
            TabKey::Container(_) => self.section = Section::Containers,
            TabKey::Image(_) => self.section = Section::Images,
            TabKey::Volume(_) => self.section = Section::Volumes,
            TabKey::Network(_) => self.section = Section::Networks,
            TabKey::Engine(_) => self.section = Section::Engines,
            TabKey::Run => {}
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
        if ix >= self.tabs.len() {
            return;
        }
        let key = self.tabs.remove(ix);
        match &key {
            TabKey::Container(id) => {
                self.pages.remove(id);
            }
            TabKey::Image(id) => {
                self.image_pages.remove(id);
            }
            TabKey::Volume(name) => {
                self.volume_pages.remove(name);
            }
            TabKey::Network(id) => {
                self.network_pages.remove(id);
            }
            TabKey::Engine(id) => {
                self.engine_pages.remove(id);
            }
            TabKey::Run => self.run = None,
            TabKey::Section(_) => {}
        }
        self.back.retain(|k| *k != key);
        self.forward.retain(|k| *k != key);
        // Closing the open tab shows its right-hand neighbour, or the left one when it was last.
        if self.active > ix {
            self.active -= 1;
        } else if self.active == ix {
            self.active = ix.min(self.tabs.len().saturating_sub(1));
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

    /// Shows a section in the explorer. Only Settings has a tab of its own; the others open a tab
    /// for each item picked in their tree.
    fn show_section(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        if section == Section::Settings {
            // Set here too: when the Settings tab is already the open one, `open` changes nothing.
            self.section = section;
            self.open(TabKey::Section(section), window, cx);
            cx.notify();
        } else {
            self.section = section;
            cx.notify();
        }
    }

    // ---- Search ----

    /// What the search box finds: containers, images, volumes, networks, engines and settings,
    /// best match first. Every word typed has to match; see [`settings::score`].
    fn search_hits(&self, cx: &App) -> Vec<SearchHit> {
        let q = self.search.read(cx).value().trim().to_lowercase();
        if q.is_empty() {
            return vec![];
        }
        let s = self.state.read(cx);
        let mut hits: Vec<(u32, SearchHit)> = vec![];
        for c in &s.containers {
            if let Some(n) = settings::score(&q, &c.name, &format!("{} container", c.image)) {
                hits.push((n, SearchHit { icon: ui::icon(IconName::Box), title: c.name.clone(), detail: format!("Container · {}", c.state_label()), nav: Nav::OpenContainer(c.id.clone(), None) }));
            }
        }
        let mut seen = HashSet::new();
        for i in s.images.iter().filter(|i| !i.is_dangling()) {
            if let Some(n) = settings::score(&q, &i.reference(), "image")
                && seen.insert(i.reference()) {
                    hits.push((n, SearchHit { icon: ui::icon(IconName::Layers), title: i.reference(), detail: format!("Image · {}", format_size(i.size)), nav: Nav::ShowImage(i.id.clone()) }));
                }
        }
        for v in &s.volumes {
            if let Some(n) = settings::score(&q, &v.name, "volume") {
                hits.push((n, SearchHit { icon: ui::icon(IconName::Database), title: v.name.clone(), detail: "Volume".into(), nav: Nav::ShowVolume(v.name.clone()) }));
            }
        }
        for n in &s.networks {
            if let Some(sc) = settings::score(&q, &n.name, &format!("network {}", n.driver)) {
                hits.push((sc, SearchHit { icon: ui::svg_icon(assets::NETWORK), title: n.name.clone(), detail: format!("Network · {}", n.driver), nav: Nav::ShowNetwork(n.id.clone()) }));
            }
        }
        for e in &s.settings.engines {
            let words = format!("engine {} endpoint socket machine distro wsl cli command-line tool path", e.kind.label());
            if let Some(n) = settings::score(&q, &e.name, &words) {
                hits.push((n, SearchHit { icon: ui::svg_icon(assets::ENGINE), title: e.name.clone(), detail: "Engine".into(), nav: Nav::ShowEngine(e.id.clone()) }));
            }
        }
        let tray = self.state.read(cx).tray;
        for e in settings::ENTRIES {
            if e.id == "close-to-tray" && !tray {
                continue;
            }
            if let Some(n) = settings::score(&q, e.title, &format!("setting settings preferences {} {}", e.detail, e.keywords)) {
                hits.push((n, SearchHit { icon: ui::icon(IconName::Settings), title: e.title.into(), detail: format!("Setting · {}", e.detail), nav: Nav::ShowSetting(e.id) }));
            }
        }
        // Best first; the sort is stable, so equal matches keep the order above.
        hits.sort_by_key(|h| std::cmp::Reverse(h.0));
        hits.into_iter().take(12).map(|(_, h)| h).collect()
    }

    // ---- Rendering ----

    /// The search box, centred on the whole window rather than on the space the title bar leaves it.
    fn render_search(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hits = if self.search_focused { self.search_hits(cx) } else { vec![] };
        let has_query = !self.search.read(cx).value().is_empty();
        // As wide as it can be without reaching the controls on either side.
        let width = (window.viewport_size().width - px(2. * TITLE_SIDE_RESERVE)).clamp(px(260.), px(640.));
        div()
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h(px(TITLE_BAR_HEIGHT))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .relative()
                    .w(width)
                    .occlude()
                    .child(
                        Input::new(&self.search)
                            .aria_label("Search")
                            .prefix(ui::icon(IconName::Search).text_color(Palette::muted()))
                            .suffix(Kbd::label(if cfg!(target_os = "macos") { "⌘K" } else { "Ctrl K" }))
                            .cleanable(true),
                    )
                    .when(self.search_focused && has_query, |d| {
                        let ix = self.search_ix;
                        d.child(deferred(
                            v_flex()
                                .occlude()
                                .absolute()
                                .top(px(36.))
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
                                        .child(hit.icon.clone().small().text_color(Palette::muted()))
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
            )
    }

    fn render_title_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = window;
        let open = self.explorer_open;

        // Every control in the bar occludes: on Windows a press anywhere the drag area is under the
        // pointer is a caption press, and the window-move loop it starts swallows the click.
        TitleBar::new().h(px(TITLE_BAR_HEIGHT)).bg(Palette::chrome()).border_b_1().border_color(Palette::border()).child(
            h_flex()
                .w_full()
                .h_full()
                .pr(px(8.))
                .gap(px(8.))
                .child(div().pl(px(2.)).child(ui::icon(IconName::Container).size(px(20.)).text_color(Palette::text())))
                .child(
                    Button::new("toggle-explorer")
                        .ghost()
                        .occlude()
                        .icon(Icon::empty().path(if open { crate::assets::SIDEBAR_SHOWN } else { crate::assets::SIDEBAR_HIDDEN }).size(px(18.)))
                        .tooltip(match (open, cfg!(target_os = "macos")) {
                            (true, true) => "Hide the sidebar (⌘B)",
                            (true, false) => "Hide the sidebar (Ctrl+B)",
                            (false, true) => "Show the sidebar (⌘B)",
                            (false, false) => "Show the sidebar (Ctrl+B)",
                        })
                        .accessibility_label("Toggle the sidebar")
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_explorer(cx))),
                )
                .child(div().flex_1())
                .child(
                    Button::new("run")
                        .primary()
                        .occlude()
                        .icon(ui::icon(IconName::Plus))
                        .label("Run")
                        .on_click(cx.listener(|this, _, w, cx| this.navigate(Nav::Run(RunPrefill::default()), w, cx))),
                ),
        )
    }

    fn toggle_explorer(&mut self, cx: &mut Context<Self>) {
        self.explorer_open = !self.explorer_open;
        let open = self.explorer_open;
        self.state.update(cx, |s, cx| {
            let mut settings = s.settings.clone();
            settings.show_explorer = open;
            s.save_settings(settings, cx);
        });
        cx.notify();
    }

    fn save_explorer_width(&mut self, cx: &mut Context<Self>) {
        let width = f32::from(self.explorer_width);
        self.state.update(cx, |s, cx| {
            if s.settings.explorer_width != width {
                let mut settings = s.settings.clone();
                settings.explorer_width = width;
                s.save_settings(settings, cx);
            }
        });
    }

    fn render_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let running = self.state.read(cx).running_jobs();
        let item = |section: Section, icon: Icon, label: &'static str, badge: usize, cx: &mut Context<Self>| {
            let on = self.section == section;
            div()
                .id(label)
                .w_full()
                .h(px(RAIL_ITEM))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(label).build(w, cx))
                .text_color(if on { Palette::text() } else { Palette::muted() })
                .when(!on, |d| d.hover(|s| s.text_color(Palette::text())))
                // The open section sits on a rounded square, the way the compact activity bar marks it.
                .child(
                    div()
                        .relative()
                        .size(px(22.))
                        .rounded(px(4.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(on, |d| d.bg(Palette::text().opacity(0.14)))
                        // Lucide leaves a 2-unit margin in its 24-unit box, so 18 px draws a glyph of
                        // about 16 px, the size of the activity bar's codicons, with a stroke near 1 px.
                        .child(icon.size(px(18.)))
                        // A count in the corner, like the activity bar's badges.
                        .when(badge > 0, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .right(px(-5.))
                                    .bottom(px(-4.))
                                    .min_w(px(15.))
                                    .h(px(15.))
                                    .px(px(3.))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(Palette::accent())
                                    .text_color(Palette::editor())
                                    .text_size(px(9.))
                                    .font_weight(FontWeight::BOLD)
                                    .child(badge.to_string()),
                            )
                        }),
                )
                .on_click(cx.listener(move |this, _, w, cx| {
                    if !this.explorer_open {
                        this.toggle_explorer(cx);
                    }
                    this.show_section(section, w, cx)
                }))
        };
        v_flex()
            .w(px(RAIL_WIDTH))
            .flex_none()
            .h_full()
            .pt(px(2.))
            .pb(px(6.))
            .bg(Palette::chrome())
            .border_r_1()
            .border_color(Palette::border())
            .child(item(Section::Containers, ui::icon(IconName::Box), "Containers", 0, cx))
            .child(item(Section::Images, ui::icon(IconName::Layers), "Images", 0, cx))
            .child(item(Section::Volumes, ui::icon(IconName::Database), "Volumes", 0, cx))
            .child(item(Section::Networks, ui::svg_icon(assets::NETWORKS), "Networks", 0, cx))
            .child(item(Section::Engines, ui::svg_icon(assets::ENGINE), "Engines", 0, cx))
            .child(div().flex_1())
            .child(item(Section::Tasks, ui::icon(IconName::ListChecks), "Tasks", running, cx))
            .child(item(Section::Settings, ui::icon(IconName::Settings), "Settings", 0, cx))
    }

    fn render_explorer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let title = match self.section {
            Section::Containers => "Containers",
            Section::Images => "Images",
            Section::Volumes => "Volumes",
            Section::Networks => "Networks",
            Section::Engines => "Engines",
            Section::Tasks => "Tasks",
            Section::Settings => "Settings",
        };
        let body = match self.section {
            Section::Containers => self.explorer_containers(cx).into_any_element(),
            Section::Images => self.explorer_images(cx).into_any_element(),
            Section::Volumes => self.explorer_volumes(cx).into_any_element(),
            Section::Networks => self.explorer_networks(cx).into_any_element(),
            Section::Engines => self.explorer_engines(cx).into_any_element(),
            Section::Tasks => self.explorer_tasks(cx).into_any_element(),
            Section::Settings => self.explorer_settings(cx).into_any_element(),
        };
        v_flex()
            .relative()
            .w(self.explorer_width)
            .flex_none()
            .h_full()
            .bg(Palette::panel())
            .border_r_1()
            .border_color(Palette::border())
            // Drag the right edge to resize; double-click it to go back to the default width.
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<ResizeExplorer>, _, cx| {
                let width = (e.event.position.x - e.bounds.origin.x).clamp(px(EXPLORER_MIN), px(EXPLORER_MAX));
                if width != this.explorer_width {
                    this.explorer_width = width;
                    cx.notify();
                }
            }))
            .child(
                h_flex()
                    .h(px(34.))
                    .pl(px(12.))
                    .pr(px(4.))
                    .child(div().flex_1().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(title))
                    .when(self.section == Section::Containers, |d| {
                        d.child(ui::header_button("ex-run", IconName::Plus, "Run a container").on_click(cx.listener(|this, _, w, cx| {
                            this.navigate(Nav::Run(RunPrefill::default()), w, cx)
                        })))
                        .child(ui::header_button("ex-collapse", IconName::ListCollapse, "Collapse all").on_click(cx.listener(|this, _, _, cx| {
                            let names: Vec<String> = groups(&this.state.read(cx).containers).into_iter().map(|g| g.0).collect();
                            if names.iter().all(|n| this.collapsed.contains(n)) {
                                this.collapsed.clear();
                            } else {
                                this.collapsed.extend(names);
                            }
                            cx.notify();
                        })))
                    })
                    .when(self.section == Section::Images, |d| {
                        d.child(ui::header_button("ex-pull", IconName::Download, "Pull an image").on_click(cx.listener(|this, _, w, cx| {
                            images::open_pull(&this.state, w, cx)
                        })))
                    })
                    .when(self.section == Section::Volumes, |d| {
                        d.child(ui::header_button("ex-new-volume", IconName::Plus, "Create a volume").on_click(cx.listener(|this, _, w, cx| {
                            volumes::open_create(&this.state, w, cx)
                        })))
                    })
                    .when(self.section == Section::Networks, |d| {
                        d.child(ui::header_button("ex-new-network", IconName::Plus, "Create a network").on_click(cx.listener(|this, _, w, cx| {
                            networks::open_create(&this.state, w, cx)
                        })))
                    })
                    .when(self.section == Section::Tasks, |d| {
                        let any = self.state.read(cx).jobs.iter().any(|j| j.state != JobState::Running);
                        d.child(ui::header_button("ex-clear-tasks", IconName::ListX, "Clear finished tasks").disabled(!any).on_click(cx.listener(|this, _, _, cx| {
                            this.state.update(cx, |s, cx| s.clear_finished_jobs(cx))
                        })))
                    })
                    .when(!matches!(self.section, Section::Settings | Section::Tasks), |d| {
                        d.child(ui::header_button("ex-refresh", IconName::RefreshCw, "Refresh").on_click(cx.listener(|this, _, _, cx| {
                            let engines = this.section == Section::Engines;
                            // For engines, check them again as well.
                            this.state.update(cx, |s, cx| if engines { s.reload(cx) } else { s.refresh(Lists::ALL, cx) })
                        })))
                    }),
            )
            .when(self.section == Section::Containers, |d| {
                let view = cx.entity().downgrade();
                d.child(
                    v_flex()
                        .px(px(8.))
                        .pb(px(6.))
                        .gap(px(6.))
                        .child(Input::new(&self.filter).h(px(26.)).aria_label("Filter containers").cleanable(true))
                        .child(ui::segmented_fill(
                            "ex-filter",
                            &[(Filter::All, "All"), (Filter::Running, "Running"), (Filter::Stopped, "Stopped")],
                            self.container_filter,
                            move |f, _, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    this.container_filter = f;
                                    cx.notify();
                                });
                            },
                        )),
                )
            })
            .child(div().id("explorer-body").flex_1().min_h_0().overflow_y_scroll().child(body))
            .child(
                resize_handle::<ResizeExplorer, ResizeExplorer>("explorer-edge", Axis::Horizontal)
                    .inside(HandleEdge::Trailing)
                    .with_appearance(std::rc::Rc::new(explorer_edge))
                    .on_drag(ResizeExplorer, |drag, _, _, cx| cx.new(|_| drag.clone()))
                    .on_double_click(cx.listener(|this, _, _, cx| {
                        this.explorer_width = px(EXPLORER_WIDTH);
                        this.save_explorer_width(cx);
                        cx.notify();
                    })),
            )
    }

    fn explorer_containers(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let nav = self.navigator(cx);
        let s = self.state.read(cx);
        let q = self.filter.read(cx).value().trim().to_lowercase();
        let filter = self.container_filter;
        let selected = match self.current() {
            Some(TabKey::Container(id)) => Some(id.clone()),
            _ => None,
        };
        let mut list = v_flex().pb(px(8.));
        let mut any = false;
        for (name, project, members) in groups(&s.containers) {
            let shown: Vec<_> = members
                .iter()
                .filter(|c| filter.keeps(c) && (q.is_empty() || c.name.to_lowercase().contains(&q) || c.image.to_lowercase().contains(&q)))
                .collect();
            if shown.is_empty() {
                continue;
            }
            any = true;
            let running = members.iter().filter(|c| c.is_running()).count();
            let open = !self.collapsed.contains(&name);
            let key = name.clone();
            let header = h_flex()
                .id(SharedString::from(format!("exg-{name}")))
                .group("exrow")
                .relative()
                .h(px(24.))
                .px(px(6.))
                .gap(px(4.))
                .cursor_pointer()
                .hover(|s| s.bg(Palette::hover()))
                .child(ui::icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }).size(px(16.)).text_color(Palette::muted()))
                .child(ui::icon(if project { IconName::Layers } else { IconName::Boxes }).size(px(16.)).text_color(Palette::muted()))
                .child(div().flex_1().truncate().font_weight(FontWeight::MEDIUM).child(name.clone()))
                .child(div().text_size(px(12.)).text_color(Palette::muted()).when(project, |d| d.group_hover("exrow", |s| s.invisible())).child(format!("{running}/{}", members.len())))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.collapsed.remove(&key) {
                        this.collapsed.insert(key.clone());
                    }
                    cx.notify();
                }));
            list = if project {
                let (s1, s2, p1, p2) = (self.state.clone(), self.state.clone(), name.clone(), name.clone());
                list.child(
                    header
                        .child(row_menu_button(
                            SharedString::from(format!("exgm-{name}")),
                            format!("Actions for {name}"),
                            move |menu, _, _| containers::project_menu(s1.clone(), p1.clone(), menu),
                        ))
                        .context_menu(move |menu, _, _| containers::project_menu(s2.clone(), p2.clone(), menu)),
                )
            } else {
                list.child(header)
            };
            if !open {
                continue;
            }
            for c in shown {
                let id = c.id.clone();
                let on = selected.as_deref() == Some(c.id.as_str());
                let port = c.ports.iter().find_map(|p| p.public).map(|p| p.to_string()).unwrap_or_default();
                let (s1, s2, n1, n2, c1, c2) = (self.state.clone(), self.state.clone(), nav.clone(), nav.clone(), c.clone(), c.clone());
                list = list.child(
                    h_flex()
                        .id(SharedString::from(format!("exc-{}", c.id)))
                        .group("exrow")
                        .relative()
                        .h(px(24.))
                        .pl(px(28.))
                        .pr(px(8.))
                        .gap(px(8.))
                        .cursor_pointer()
                        .when(on, |d| d.bg(Palette::selected()))
                        .when(!on, |d| d.hover(|s| s.bg(Palette::hover())))
                        .child(ui::dot(ui::state_color(c.state), 8.))
                        .child(div().flex_1().min_w_0().truncate().child(c.name.clone()))
                        // Hidden while the row shows its "…" in the same place.
                        .child(div().text_size(px(12.)).text_color(Palette::muted()).group_hover("exrow", |s| s.invisible()).child(port))
                        .child(row_menu_button(
                            SharedString::from(format!("excm-{}", c.id)),
                            format!("Actions for {}", c.name),
                            move |menu, _, _| containers::container_menu(s1.clone(), n1.clone(), c1.clone(), menu),
                        ))
                        .on_click(cx.listener(move |this, _, w, cx| this.navigate(Nav::OpenContainer(id.clone(), None), w, cx)))
                        .context_menu(move |menu, _, _| containers::container_menu(s2.clone(), n2.clone(), c2.clone(), menu)),
                );
            }
        }
        if !any {
            let text = if !s.loaded {
                "Loading…"
            } else if s.containers.is_empty() {
                "No containers yet."
            } else {
                "Nothing matches."
            };
            list = list.child(div().px(px(12.)).py(px(6.)).text_color(Palette::muted()).child(text));
        }
        list
    }

    /// The navigation callback the item menus use to open a tab.
    fn navigator(&self, cx: &mut Context<Self>) -> Navigate {
        let view = cx.entity().downgrade();
        Rc::new(move |nav, w, cx| {
            let _ = view.update(cx, |this, cx| this.navigate(nav, w, cx));
        })
    }

    /// A row in the image, volume or network tree. A click opens the item's tab; a right-click,
    /// or the "…" shown on hover, opens its menu.
    #[allow(clippy::too_many_arguments)]
    fn explorer_row(
        &self,
        id: String,
        lead: AnyElement,
        title: String,
        detail: String,
        on: bool,
        nav: Nav,
        menu: RowMenu,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let menu2 = menu.clone();
        h_flex()
            .id(SharedString::from(format!("ex-{id}")))
            .group("exrow")
            .relative()
            .h(px(24.))
            .px(px(10.))
            .gap(px(8.))
            .cursor_pointer()
            .when(on, |d| d.bg(Palette::selected()))
            .when(!on, |d| d.hover(|s| s.bg(Palette::hover())))
            .child(lead)
            .child(div().flex_1().min_w_0().truncate().child(title.clone()))
            // Hidden while the row shows its "…" in the same place.
            .child(div().text_size(px(12.)).text_color(Palette::muted()).group_hover("exrow", |s| s.invisible()).child(detail))
            .child(row_menu_button(SharedString::from(format!("exm-{id}")), format!("Actions for {title}"), move |m, _, cx| menu(m, cx)))
            .on_click(cx.listener(move |this, _, w, cx| this.navigate(nav.clone(), w, cx)))
            .context_menu(move |m, _, cx| menu2(m, cx))
    }

    /// The icon at the start of a tree row.
    fn tree_icon(icon: Icon) -> AnyElement {
        icon.size(px(16.)).text_color(Palette::muted()).into_any_element()
    }

    /// The line a tree shows when it has no rows.
    fn explorer_note(&self, nothing: &'static str, cx: &App) -> Div {
        let text = if self.state.read(cx).loaded { nothing } else { "Loading…" };
        div().px(px(12.)).py(px(6.)).text_color(Palette::muted()).child(text)
    }

    fn explorer_images(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = self.state.read(cx).images.clone();
        // Tagged images by name, then the untagged ones.
        list.sort_by(|a, b| a.is_dangling().cmp(&b.is_dangling()).then(a.repository.cmp(&b.repository)).then(a.tag.cmp(&b.tag)));
        let selected = match self.current() {
            Some(TabKey::Image(id)) => Some(id.clone()),
            _ => None,
        };
        let nav = self.navigator(cx);
        let mut rows = v_flex().pb(px(8.));
        if list.is_empty() {
            rows = rows.child(self.explorer_note("No images yet.", cx));
        }
        for i in list {
            let (state, nav, image) = (self.state.clone(), nav.clone(), i.clone());
            rows = rows.child(self.explorer_row(
                format!("i-{}-{}-{}", i.id, i.repository, i.tag),
                Self::tree_icon(ui::icon(IconName::Layers)),
                images::label(&i),
                format_size(i.size),
                selected.as_deref() == Some(i.id.as_str()),
                Nav::ShowImage(i.id.clone()),
                Rc::new(move |m, _| images::menu(state.clone(), nav.clone(), image.clone(), m)),
                cx,
            ));
        }
        rows
    }

    fn explorer_volumes(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = self.state.read(cx).volumes.clone();
        // Named volumes first, then the ones Docker named.
        list.sort_by(|a, b| a.is_anonymous().cmp(&b.is_anonymous()).then(a.name.cmp(&b.name)));
        let selected = match self.current() {
            Some(TabKey::Volume(name)) => Some(name.clone()),
            _ => None,
        };
        let mut rows = v_flex().pb(px(8.));
        if list.is_empty() {
            rows = rows.child(self.explorer_note("No volumes yet.", cx));
        }
        for v in list {
            let (state, name) = (self.state.clone(), v.name.clone());
            rows = rows.child(self.explorer_row(
                format!("v-{}", v.name),
                Self::tree_icon(ui::icon(IconName::Database)),
                volumes::label(&v),
                v.size.map(format_size).unwrap_or_default(),
                selected.as_deref() == Some(v.name.as_str()),
                Nav::ShowVolume(v.name.clone()),
                Rc::new(move |m, _| volumes::menu(state.clone(), name.clone(), m)),
                cx,
            ));
        }
        rows
    }

    fn explorer_networks(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = self.state.read(cx).networks.clone();
        // The networks people made first, then Docker's own.
        list.sort_by(|a, b| a.is_built_in().cmp(&b.is_built_in()).then(a.name.cmp(&b.name)));
        let selected = match self.current() {
            Some(TabKey::Network(id)) => Some(id.clone()),
            _ => None,
        };
        let mut rows = v_flex().pb(px(8.));
        if list.is_empty() {
            rows = rows.child(self.explorer_note("No networks.", cx));
        }
        for n in list {
            let (state, network) = (self.state.clone(), n.clone());
            rows = rows.child(self.explorer_row(
                format!("n-{}", n.id),
                Self::tree_icon(ui::svg_icon(assets::NETWORK)),
                n.name.clone(),
                n.driver.clone(),
                selected.as_deref() == Some(n.id.as_str()),
                Nav::ShowNetwork(n.id.clone()),
                Rc::new(move |m, _| networks::menu(state.clone(), network.clone(), m)),
                cx,
            ));
        }
        rows
    }

    fn explorer_engines(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let engines = s.settings.engines.clone();
        let statuses: Vec<_> = engines.iter().map(|e| engine::status(s, e)).collect();
        let selected = match self.current() {
            Some(TabKey::Engine(id)) => Some(id.clone()),
            _ => None,
        };
        let mut rows = v_flex().pb(px(8.));
        for (e, (color, label)) in engines.into_iter().zip(statuses) {
            let (state, engine) = (self.state.clone(), e.clone());
            // The dot sits in an icon-sized box, so the names line up with the other trees.
            let lead = div().size(px(16.)).flex().items_center().justify_center().child(ui::dot(color, 8.)).into_any_element();
            rows = rows.child(self.explorer_row(
                format!("e-{}", e.id),
                lead,
                e.name.clone(),
                label,
                selected.as_deref() == Some(e.id.as_str()),
                Nav::ShowEngine(e.id.clone()),
                Rc::new(move |m, cx| engine::menu(state.clone(), engine.clone(), m, cx)),
                cx,
            ));
        }
        rows
    }

    fn explorer_tasks(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let jobs = self.state.read(cx).jobs.clone();
        let mut rows = v_flex().pb(px(8.));
        if jobs.is_empty() {
            rows = rows.child(div().px(px(12.)).py(px(6.)).text_color(Palette::muted()).child("Nothing is running. Pulls, engine starts and other actions show here while they run."));
        }
        // Running first, newest first within each.
        let (running, finished): (Vec<Job>, Vec<Job>) = jobs.into_iter().partition(|j| j.state == JobState::Running);
        for job in running.into_iter().chain(finished) {
            rows = rows.child(task_row(job, self.state.read(cx).window_active));
        }
        rows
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
                .child(ui::icon(icon).size(px(16.)).text_color(Palette::muted()))
                .child(label)
                .on_click(cx.listener(move |this, _, w, cx| {
                    this.settings.update(cx, |v, cx| v.scroll_to(id, cx));
                    this.show_section(Section::Settings, w, cx);
                }))
        };
        v_flex()
            .child(item("general", IconName::SlidersHorizontal, "General", cx))
            .child(item("terminal", IconName::SquareTerminal, "Terminal", cx))
    }

    fn tab_label(&self, key: &TabKey, cx: &App) -> (Icon, String, Option<Hsla>) {
        match key {
            TabKey::Section(s) => match s {
                Section::Containers => (ui::icon(IconName::Box), "Containers".into(), None),
                Section::Images => (ui::icon(IconName::Layers), "Images".into(), None),
                Section::Volumes => (ui::icon(IconName::Database), "Volumes".into(), None),
                Section::Networks => (ui::svg_icon(assets::NETWORKS), "Networks".into(), None),
                Section::Engines => (ui::svg_icon(assets::ENGINE), "Engines".into(), None),
                Section::Tasks => (ui::icon(IconName::ListChecks), "Tasks".into(), None),
                Section::Settings => (ui::icon(IconName::Settings), "Settings".into(), None),
            },
            TabKey::Container(id) => {
                let s = self.state.read(cx);
                match s.container(id) {
                    Some(c) => (ui::icon(IconName::Box), c.name.clone(), Some(ui::state_color(c.state))),
                    None => (ui::icon(IconName::Box), self.pages.get(id).map(|p| p.read(cx).name()).unwrap_or_else(|| id[..12.min(id.len())].to_string()), Some(Palette::faint())),
                }
            }
            TabKey::Image(id) => {
                let name = match self.state.read(cx).images.iter().find(|i| &i.id == id) {
                    Some(i) => images::label(i),
                    None => self.image_pages.get(id).map(|p| p.read(cx).name()).unwrap_or_default(),
                };
                (ui::icon(IconName::Layers), name, None)
            }
            TabKey::Volume(name) => (ui::icon(IconName::Database), name.clone(), None),
            TabKey::Network(id) => {
                let name = match self.state.read(cx).networks.iter().find(|n| &n.id == id) {
                    Some(n) => n.name.clone(),
                    None => self.network_pages.get(id).map(|p| p.read(cx).name()).unwrap_or_default(),
                };
                (ui::svg_icon(assets::NETWORK), name, None)
            }
            TabKey::Engine(id) => {
                let name = self.state.read(cx).settings.engines.iter().find(|e| &e.id == id).map(|e| e.name.clone()).unwrap_or_default();
                (ui::svg_icon(assets::ENGINE), name, None)
            }
            TabKey::Run => (ui::icon(IconName::Play), "Run container".into(), None),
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
                            .pr(px(4.))
                            .gap(px(6.))
                            .border_r_1()
                            .border_color(Palette::border())
                            .cursor_pointer()
                            .when(on, |d| d.bg(Palette::editor()).text_color(Palette::text()))
                            .when(!on, |d| d.text_color(Palette::muted()).hover(|s| s.bg(Palette::hover())))
                            .map(|d| match dot {
                                Some(c) => d.child(ui::dot(c, 7.)),
                                None => d.child(icon.small()),
                            })
                            .child(label)
                            .child(
                                    div()
                                        .id(("close", ix))
                                        .size(px(18.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(3.))
                                        .when(!on, |d| d.invisible().group_hover("tab", |s| s.visible()))
                                        .hover(|s| s.bg(Palette::selected()))
                                        .child(ui::icon(IconName::X).small())
                                        .on_click(cx.listener(move |this, _, w, cx| {
                                            cx.stop_propagation();
                                            this.close(ix, w, cx);
                                        })),
                            )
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
                                    for ix in (0..this.tabs.len()).rev() {
                                        if ix != keep {
                                            this.close(ix, w, cx);
                                        }
                                    }
                                });
                            }))
                            .item(PopupMenuItem::new("Close all tabs").on_click(move |_, w, cx| {
                                let _ = v2.update(cx, |this, cx| {
                                    for ix in (0..this.tabs.len()).rev() {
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
        let key = self.current().cloned();
        let needs_engine = !matches!(key, Some(TabKey::Section(Section::Settings) | TabKey::Engine(_)));
        if needs_engine && !s.is_running() {
            return self.render_engine_gate(cx).into_any_element();
        }
        let Some(key) = key else {
            return self.render_nothing_open(cx).into_any_element();
        };
        match key {
            TabKey::Section(Section::Settings) => self.settings.clone().into_any_element(),
            // Only Settings has a section tab; the other sections open a tab per item.
            TabKey::Section(_) => div().into_any_element(),
            TabKey::Container(id) => match self.pages.get(&id) {
                Some(p) => p.clone().into_any_element(),
                None => div().into_any_element(),
            },
            TabKey::Image(id) => match self.image_pages.get(&id) {
                Some(p) => p.clone().into_any_element(),
                None => div().into_any_element(),
            },
            TabKey::Volume(name) => match self.volume_pages.get(&name) {
                Some(p) => p.clone().into_any_element(),
                None => div().into_any_element(),
            },
            TabKey::Network(id) => match self.network_pages.get(&id) {
                Some(p) => p.clone().into_any_element(),
                None => div().into_any_element(),
            },
            TabKey::Engine(id) => match self.engine_pages.get(&id) {
                Some(p) => p.clone().into_any_element(),
                None => div().into_any_element(),
            },
            TabKey::Run => match &self.run {
                Some(r) => r.clone().into_any_element(),
                None => div().into_any_element(),
            },
        }
    }

    /// What the main area shows when no tab is open.
    fn render_nothing_open(&self, cx: &mut Context<Self>) -> impl IntoElement {
        ui::empty("Nothing open", Some("Pick something in the sidebar to see its details, or run a new container.".into())).child(
            Button::new("empty-run")
                .primary()
                .mt(px(8.))
                .icon(ui::icon(IconName::Plus))
                .label("Run a container")
                .on_click(cx.listener(|this, _, w, cx| this.navigate(Nav::Run(RunPrefill::default()), w, cx))),
        )
    }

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
                        let id = this.state.read(cx).current_engine().map(|e| e.id);
                        match id {
                            Some(id) => this.navigate(Nav::ShowEngine(id), w, cx),
                            None => this.show_section(Section::Engines, w, cx),
                        }
                    }))),
            )
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let engine = s.current_engine().map(|e| e.name).unwrap_or_else(|| "No engine".into());
        let version = s.info.as_ref().map(|i| format!(" · {}", i.version)).unwrap_or_default();
        let cpu: f64 = s.usage.values().map(|u| u.cpu_percent).sum();
        let mem: u64 = s.usage.values().map(|u| u.memory).sum();
        let total = s.info.as_ref().map(|i| i.memory).unwrap_or(0);
        let unread = s.unread;
        let activity = s.activity.clone();
        let state = self.state.clone();
        let running = s.running_jobs();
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
            // The engine in use, and the menu to switch, start or restart it.
            .child({
                let state = state.clone();
                Button::new("status-engine")
                    .ghost()
                    .xsmall()
                    .ml(px(-6.))
                    .child(h_flex().gap(px(6.)).text_color(Palette::muted()).child(ui::dot(status_color(&s.status), 7.)).child(format!("{engine}{version}")))
                    .tooltip("Switch engine")
                    .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, cx| engine_menu(&state, menu, cx))
            })
            .when(s.is_running(), |d| {
                d.child(format!("{} running · {} containers", s.running_count(), s.containers.len()))
                    .child(format!("{} images", format_size(s.images_size())))
            })
            .when(running > 0, |d| {
                d.child(
                    h_flex()
                        .id("status-tasks")
                        .gap(px(6.))
                        .cursor_pointer()
                        .hover(|s| s.text_color(Palette::text()))
                        .when(s.window_active, |d| d.child(Spinner::new().xsmall()))
                        .child(if running == 1 { "1 task running".to_string() } else { format!("{running} tasks running") })
                        .on_click(cx.listener(|this, _, w, cx| {
                            if !this.explorer_open {
                                this.toggle_explorer(cx);
                            }
                            this.show_section(Section::Tasks, w, cx)
                        })),
                )
            })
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
                            .w(px(400.))
                            .gap(px(4.))
                            .child(
                                h_flex()
                                    .pb(px(4.))
                                    .border_b_1()
                                    .border_color(Palette::divider())
                                    .child(div().flex_1().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child("Activity"))
                                    .child(div().text_size(px(12.)).text_color(Palette::muted()).child(match activity.len() {
                                        0 => String::new(),
                                        1 => "1 event".into(),
                                        n => format!("{} events", n.min(30)),
                                    })),
                            )
                            .when(activity.is_empty(), |d| d.child(div().py(px(8.)).text_color(Palette::muted()).child("Nothing yet.")))
                            .child(
                                v_flex()
                                    .id("activity-list")
                                    .max_h(px(380.))
                                    .overflow_y_scroll()
                                    .children(activity.iter().take(30).enumerate().map(|(ix, a)| {
                                        let (icon, color) = match a.tone {
                                            Tone::Error => (IconName::CircleX, Palette::red()),
                                            Tone::Warning => (IconName::TriangleAlert, Palette::yellow()),
                                            Tone::Success => (IconName::CircleCheck, Palette::green()),
                                        };
                                        // The icon sits on the first line; the message wraps beside it and the time keeps its own column.
                                        h_flex()
                                            .id(("activity", ix))
                                            .items_start()
                                            .gap(px(8.))
                                            .px(px(4.))
                                            .py(px(6.))
                                            .rounded(px(4.))
                                            .hover(|s| s.bg(Palette::hover()))
                                            .child(div().flex_none().pt(px(2.)).child(ui::icon(icon).size(px(14.)).text_color(color)))
                                            .child(div().flex_1().min_w_0().text_size(px(13.)).line_height(px(18.)).line_clamp(4).child(a.message.clone()))
                                            .child(div().flex_none().pt(px(1.)).text_size(px(11.)).text_color(Palette::faint()).child(a.at.format("%H:%M").to_string()))
                                    })),
                            )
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
        v_flex()
            .id("workspace")
            .relative()
            .track_focus(&self.focus)
            .key_context("Workspace")
            .size_full()
            // The theme's base size is GPUI Kit's rem, which sizes its menus, inputs and buttons; the
            // app's own text stays at VS Code's 13 px.
            .text_size(px(13.))
            .bg(Palette::editor())
            .text_color(Palette::text())
            .on_action(cx.listener(|this, _: &FocusSearch, w, cx| this.search.update(cx, |s, cx| s.focus(w, cx))))
            .on_action(cx.listener(|this, _: &CloseTab, w, cx| {
                let ix = this.active;
                this.close(ix, w, cx);
            }))
            .on_action(cx.listener(|this, _: &GoBack, w, cx| this.go_back(w, cx)))
            .on_action(cx.listener(|this, _: &ToggleExplorer, _, cx| this.toggle_explorer(cx)))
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
            // Save the explorer's width when a resize drag ends, wherever in the window it ends.
            .on_drop(cx.listener(|this, _: &ResizeExplorer, _, cx| this.save_explorer_width(cx)))
            .child(self.render_title_bar(window, cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(self.render_rail(cx))
                    .when(self.explorer_open, |d| d.child(self.render_explorer(cx)))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .children((!self.tabs.is_empty()).then(|| self.render_tabs(cx)))
                            .child(div().flex_1().min_h_0().child(self.render_content(cx))),
                    ),
            )
            .child(self.render_status_bar(cx))
            .child(self.render_search(window, cx))
    }
}

/// One task in the Tasks tree: its state, title and progress, or how it ended.
fn task_row(job: Job, active: bool) -> impl IntoElement {
    let lead = match &job.state {
        JobState::Running if !active => ui::dot(Palette::accent(), 7.).into_any_element(),
        JobState::Running => Spinner::new().xsmall().color(Palette::accent()).into_any_element(),
        JobState::Done => ui::icon(IconName::CircleCheck).size(px(16.)).text_color(Palette::green()).into_any_element(),
        JobState::Failed(_) => ui::icon(IconName::CircleX).size(px(16.)).text_color(Palette::red()).into_any_element(),
    };
    let right = match (&job.state, job.progress, job.ended) {
        (JobState::Running, Some(p), _) => format!("{}%", (p * 100.).floor() as i64),
        (JobState::Running, None, _) => String::new(),
        (_, _, Some(end)) => end.format("%H:%M").to_string(),
        _ => String::new(),
    };
    let note = match &job.state {
        JobState::Running => job.detail.clone(),
        JobState::Done => job.ended.map(|e| format!("Done in {}", took(e - job.started))).unwrap_or_default(),
        JobState::Failed(e) => e.clone(),
    };
    let running = job.state == JobState::Running;
    let failed = matches!(job.state, JobState::Failed(_));
    v_flex()
        .id(SharedString::from(format!("task-{}", job.id)))
        .px(px(10.))
        .py(px(4.))
        .gap(px(3.))
        .hover(|s| s.bg(Palette::hover()))
        .child(
            h_flex()
                .h(px(18.))
                .gap(px(8.))
                .child(div().size(px(16.)).flex_none().flex().items_center().justify_center().child(lead))
                .child(div().flex_1().min_w_0().truncate().child(job.title.clone()))
                .child(div().text_size(px(12.)).text_color(Palette::muted()).child(right)),
        )
        .when(running && active, |d| {
            let bar = gpui_kit::component::progress::Progress::new(("task-bar", job.id as usize)).with_size(gpui_kit::component::Size::Size(px(3.))).color(Palette::accent());
            let bar = match job.progress {
                Some(p) => bar.value(p * 100.),
                None => bar.loading(true),
            };
            d.child(div().pl(px(24.)).child(bar))
        })
        .when(!note.is_empty(), |d| {
            d.child(div().pl(px(24.)).text_size(px(12.)).text_color(if failed { Palette::red_text() } else { Palette::muted() }).line_clamp(3).child(note))
        })
}

/// "4 s", "2 min 5 s".
fn took(d: chrono::TimeDelta) -> String {
    let secs = d.num_seconds().max(0);
    match secs {
        0 => "under a second".into(),
        1..=59 => format!("{secs} s"),
        _ => format!("{} min {} s", secs / 60, secs % 60),
    }
}
