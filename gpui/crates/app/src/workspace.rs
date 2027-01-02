//! The window: a title bar, the sidebar, and the page that is open.

use std::rc::Rc;

use containerui_core::hub::EngineStatus;
use containerui_core::model::Key;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{Icon, Sizable as _, TitleBar, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::assets;
use crate::nav::{Nav, RunPrefill, Section};
use crate::state::{AppState, Notice, Tone};
use crate::theme::Palette;
use crate::ui;
use crate::views::activity::ActivityPage;
use crate::views::container::ContainerPage;
use crate::views::engines::{self, EnginesPage};
use crate::views::images::ImagePage;
use crate::views::list::ListPage;
use crate::views::networks::NetworkPage;
use crate::views::run::{Done, RunView};
use crate::views::settings::SettingsPage;
use crate::views::volumes::VolumePage;

actions!(containerui, [FocusSearch, GoBack, GoForward, Reload]);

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
        KeyBinding::new(crate::cmd!("f"), FocusSearch, None),
        KeyBinding::new("alt-left", GoBack, None),
        KeyBinding::new("alt-right", GoForward, None),
        KeyBinding::new("f5", Reload, None),
        KeyBinding::new(crate::cmd!("r"), Reload, None),
    ]);
}

const TITLE_BAR_HEIGHT: f32 = 38.;
const SIDEBAR_WIDTH: f32 = 220.;

/// Where the window is, for going back and forward.
#[derive(Clone, Debug, PartialEq)]
enum Page {
    /// A list, of everything or of one engine's.
    List(Section, Option<String>),
    Container(Key),
    Image(Key),
    Volume(Key),
    Network(Key),
    Run,
    Engines,
    Settings,
    Activity,
}

impl Page {
    /// The sidebar item it belongs to.
    fn section(&self) -> Option<Section> {
        match self {
            Page::List(s, _) => Some(*s),
            Page::Container(_) | Page::Run => Some(Section::Containers),
            Page::Image(_) => Some(Section::Images),
            Page::Volume(_) => Some(Section::Volumes),
            Page::Network(_) => Some(Section::Networks),
            Page::Engines | Page::Settings | Page::Activity => None,
        }
    }
}

/// The view of the page that is open.
enum View {
    List(Entity<ListPage>),
    Container(Entity<ContainerPage>),
    Image(Entity<ImagePage>),
    Volume(Entity<VolumePage>),
    Network(Entity<NetworkPage>),
    Run(Entity<RunView>),
    Engines(Entity<EnginesPage>),
    Settings(Entity<SettingsPage>),
    Activity(Entity<ActivityPage>),
}

impl View {
    fn element(&self) -> AnyElement {
        match self {
            View::List(v) => v.clone().into_any_element(),
            View::Container(v) => v.clone().into_any_element(),
            View::Image(v) => v.clone().into_any_element(),
            View::Volume(v) => v.clone().into_any_element(),
            View::Network(v) => v.clone().into_any_element(),
            View::Run(v) => v.clone().into_any_element(),
            View::Engines(v) => v.clone().into_any_element(),
            View::Settings(v) => v.clone().into_any_element(),
            View::Activity(v) => v.clone().into_any_element(),
        }
    }
}

pub struct Workspace {
    state: Entity<AppState>,
    page: Page,
    view: View,
    /// What the open page asks the window to do.
    _view_subs: Vec<Subscription>,
    back: Vec<Page>,
    forward: Vec<Page>,
    /// The lists stay, each with what was searched for in it.
    lists: [Entity<ListPage>; 4],
    /// The Run form, kept until it's used or cancelled, so a look elsewhere doesn't empty it.
    run: Option<(Entity<RunView>, Subscription)>,
    focus: FocusHandle,
    _subs: Vec<Subscription>,
}

impl Workspace {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        state.update(cx, |s, cx| s.set_window_visible(window.is_visible(), cx));
        let lists = Section::ALL.map(|section| cx.new(|cx| ListPage::new(state.clone(), section, window, cx)));
        let mut subs = vec![
            cx.observe_window_visibility(window, |this, visibility, _, cx| {
                this.state.update(cx, |s, cx| s.set_window_visible(visibility.is_visible(), cx));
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
            // Follow the system between light and dark while the setting says to.
            cx.observe_window_appearance(window, |this, _, cx| {
                let appearance = this.state.read(cx).settings.appearance;
                if appearance == containerui_core::settings::Appearance::System {
                    crate::theme::apply(appearance, cx);
                }
            }),
        ];
        for list in &lists {
            subs.push(cx.subscribe_in(list, window, Self::on_nav));
        }
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        // Once more after the first frame: otherwise the window comes up with a search box focused.
        cx.defer_in(window, |this: &mut Self, window, cx| window.focus(&this.focus, cx));
        Self {
            state,
            page: Page::List(Section::Containers, None),
            view: View::List(lists[0].clone()),
            _view_subs: vec![],
            back: vec![],
            forward: vec![],
            lists,
            run: None,
            focus,
            _subs: subs,
        }
    }

    // ---- Navigation ----

    fn on_nav<T: EventEmitter<Nav>>(&mut self, _: &Entity<T>, nav: &Nav, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(nav.clone(), window, cx);
    }

    pub fn navigate(&mut self, nav: Nav, window: &mut Window, cx: &mut Context<Self>) {
        match nav {
            // Back to the list as it was left: of one engine's when that's what it showed.
            Nav::List(section) => {
                let was = self.back.iter().rev().find_map(|p| match p {
                    Page::List(s, engine) if *s == section => Some(engine.clone()),
                    _ => None,
                });
                self.open(Page::List(section, was.flatten()), window, cx);
            }
            Nav::OpenContainer(key, tab) => {
                self.open(Page::Container(key), window, cx);
                if let (Some(tab), View::Container(page)) = (tab, &self.view) {
                    page.update(cx, |p, cx| p.show(tab, cx));
                }
            }
            Nav::ShowImage(key) => self.open(Page::Image(key), window, cx),
            Nav::ShowVolume(key) => self.open(Page::Volume(key), window, cx),
            Nav::ShowNetwork(key) => self.open(Page::Network(key), window, cx),
            Nav::Engines(setup) => {
                self.open(Page::Engines, window, cx);
                if let (Some(id), View::Engines(page)) = (setup, &self.view) {
                    page.update(cx, |p, cx| p.open_setup(&id, window, cx));
                }
            }
            Nav::Run(prefill) => {
                // The button alone goes back to a form that was started; an image starts a new one.
                let keep = prefill.image.is_none() && self.run.as_ref().is_some_and(|(r, _)| !r.read(cx).is_running());
                if !keep {
                    self.run = Some(self.new_run(prefill, window, cx));
                }
                if self.page == Page::Run {
                    self.show(Page::Run, window, cx);
                } else {
                    self.open(Page::Run, window, cx);
                }
            }
        }
    }

    fn new_run(&self, prefill: RunPrefill, window: &mut Window, cx: &mut Context<Self>) -> (Entity<RunView>, Subscription) {
        let run = cx.new(|cx| RunView::new(self.state.clone(), prefill, window, cx));
        let sub = cx.subscribe_in(&run, window, |this, _, done: &Done, window, cx| {
            this.run = None;
            this.back.retain(|p| *p != Page::Run);
            this.forward.retain(|p| *p != Page::Run);
            // When it finishes after a move elsewhere, that is left alone.
            if this.page == Page::Run {
                let next = match &done.0 {
                    Some(key) => Page::Container(key.clone()),
                    None => this.back.pop().unwrap_or(Page::List(Section::Containers, None)),
                };
                this.show(next, window, cx);
            }
        });
        (run, sub)
    }

    fn open(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if self.page == page {
            return;
        }
        self.back.push(self.page.clone());
        if self.back.len() > 50 {
            self.back.remove(0);
        }
        self.forward.clear();
        self.show(page, window, cx);
    }

    fn show(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        // The box that had the cursor may be going.
        window.focus(&self.focus, cx);
        let state = self.state.clone();
        macro_rules! open {
            ($kind:ident, $view:expr) => {{
                let view = cx.new($view);
                (View::$kind(view.clone()), vec![cx.subscribe_in(&view, window, Self::on_nav)])
            }};
        }
        let (view, subs) = match &page {
            Page::List(section, engine) => {
                let list = self.lists[Section::ALL.iter().position(|s| s == section).unwrap_or(0)].clone();
                list.update(cx, |l, cx| l.show_engine(engine.clone(), cx));
                (View::List(list), vec![])
            }
            Page::Container(key) => open!(Container, |cx| ContainerPage::new(state, key.clone(), Default::default(), cx)),
            Page::Image(key) => open!(Image, |cx| ImagePage::new(state, key.clone(), cx)),
            Page::Volume(key) => open!(Volume, |cx| VolumePage::new(state, key.clone(), cx)),
            Page::Network(key) => open!(Network, |cx| NetworkPage::new(state, key.clone(), cx)),
            Page::Engines => open!(Engines, |cx| EnginesPage::new(state, cx)),
            Page::Settings => open!(Settings, |cx| SettingsPage::new(state, window, cx)),
            Page::Activity => (View::Activity(cx.new(|cx| ActivityPage::new(state, cx))), vec![]),
            Page::Run => {
                let run = match &self.run {
                    Some((run, _)) => run.clone(),
                    None => {
                        let new = self.new_run(RunPrefill::default(), window, cx);
                        let run = new.0.clone();
                        self.run = Some(new);
                        run
                    }
                };
                run.update(cx, |r, cx| r.focus(window, cx));
                (View::Run(run), vec![])
            }
        };
        self.page = page;
        self.view = view;
        self._view_subs = subs;
        cx.notify();
    }

    fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = self.back.pop() {
            self.forward.push(self.page.clone());
            self.show(page, window, cx);
        }
    }

    fn go_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = self.forward.pop() {
            self.back.push(self.page.clone());
            self.show(page, window, cx);
        }
    }

    /// Puts the cursor in the page's search box, or in the containers' when it has none.
    fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.view {
            View::List(v) => v.clone().update(cx, |v, cx| v.focus_find(window, cx)),
            View::Container(v) => v.clone().update(cx, |v, cx| v.focus_find(window, cx)),
            View::Settings(v) => v.clone().update(cx, |v, cx| v.focus_find(window, cx)),
            _ => {
                self.open(Page::List(Section::Containers, None), window, cx);
                self.lists[0].clone().update(cx, |v, cx| v.focus_find(window, cx));
            }
        }
    }

    /// Narrows the list that is open to one engine, or widens it again. From any other page it
    /// opens the engine's containers.
    fn toggle_engine(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let (section, current) = match &self.page {
            Page::List(section, engine) => (*section, engine.clone()),
            _ => (Section::Containers, None),
        };
        // An engine that is another one by a second name has its things listed under that one.
        let id = self.state.read(cx).engine(&id).same_as.unwrap_or(id);
        let next = (current.as_ref() != Some(&id)).then_some(id);
        self.open(Page::List(section, next), window, cx);
    }

    // ---- Rendering ----

    fn render_title_bar(&self) -> impl IntoElement {
        TitleBar::new().h(px(TITLE_BAR_HEIGHT)).bg(Palette::chrome()).border_b_1().border_color(Palette::border()).child(
            h_flex()
                .h_full()
                .pl(px(4.))
                .gap(px(10.))
                .text_size(px(13.))
                .text_color(Palette::muted())
                .child(ui::icon(IconName::Container).size(px(18.)))
                .child("ContainerUI"),
        )
    }

    fn sidebar_item(&self, id: &'static str, icon: Icon, label: &'static str, on: bool) -> Stateful<Div> {
        h_flex()
            .id(id)
            .role(Role::Link)
            .aria_label(label)
            .aria_selected(on)
            .flex_none()
            .h(px(34.))
            .px(px(10.))
            .gap(px(10.))
            .rounded(px(5.))
            .cursor_pointer()
            .when(on, |d| d.bg(Palette::selected()))
            .when(!on, |d| d.text_color(Palette::muted()).hover(|s| s.text_color(Palette::text())))
            .child(icon.size(px(17.)))
            .child(div().flex_1().min_w_0().truncate().child(label))
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let section = self.page.section();
        let shown = match &self.page {
            Page::List(_, engine) => engine.clone(),
            _ => None,
        };
        let engines: Vec<_> = s.settings.enabled_engines().map(|e| (e.id.clone(), e.name.clone(), s.engine(&e.id).status)).collect();
        let (jobs, animate) = (s.jobs.len(), s.on_screen());
        let activity = jobs > 0 || !s.activity.is_empty() || self.page == Page::Activity;
        let updates = s.updates_available();
        let icon = |s: Section| match s {
            Section::Containers => ui::icon(IconName::Box),
            Section::Images => ui::icon(IconName::Layers),
            Section::Volumes => ui::icon(IconName::Database),
            Section::Networks => ui::svg_icon(assets::NETWORKS),
        };
        let engine_rows: Vec<_> = engines.into_iter().map(|(id, name, status)| self.engine_row(id, name, status, shown.as_deref(), cx)).collect();
        v_flex()
            .w(px(SIDEBAR_WIDTH))
            .flex_none()
            .h_full()
            .p(px(12.))
            .gap(px(2.))
            .bg(Palette::chrome())
            .border_r_1()
            .border_color(Palette::border())
            .children(Section::ALL.map(|item| {
                self.sidebar_item(item.label(), icon(item), item.label(), section == Some(item))
                    .on_click(cx.listener(move |this, _, w, cx| this.open(Page::List(item, None), w, cx)))
            }))
            .child(div().flex_1())
            .child(
                h_flex()
                    .id("engines")
                    .role(Role::Link)
                    .aria_label("Engines")
                    .flex_none()
                    .h(px(30.))
                    .px(px(10.))
                    .gap(px(6.))
                    .text_size(px(13.))
                    .text_color(if self.page == Page::Engines { Palette::text() } else { Palette::muted() })
                    .cursor_pointer()
                    .hover(|s| s.text_color(Palette::text()))
                    .child(div().flex_1().child("Engines"))
                    .when(updates > 0, |d| d.child(div().text_color(Palette::accent()).child(if updates == 1 { "1 update".to_string() } else { format!("{updates} updates") })))
                    .child(ui::icon(IconName::ChevronRight).small())
                    .on_click(cx.listener(|this, _, w, cx| this.navigate(Nav::Engines(None), w, cx))),
            )
            .child(v_flex().id("engine-rows").flex_none().max_h(px(230.)).overflow_y_scroll().children(engine_rows))
            .child(div().flex_none().h(px(8.)))
            .when(activity, |d| {
                d.child(
                    self.sidebar_item("activity", ui::icon(IconName::Bell), "Activity", self.page == Page::Activity)
                        .when(jobs > 0 && animate, |d| d.child(Spinner::new().xsmall()))
                        .when(jobs > 0, |d| d.child(ui::muted(jobs.to_string()).text_size(px(13.))))
                        .on_click(cx.listener(|this, _, w, cx| this.open(Page::Activity, w, cx))),
                )
            })
            .child(
                self.sidebar_item("settings", ui::icon(IconName::Settings), "Settings", self.page == Page::Settings)
                    .on_click(cx.listener(|this, _, w, cx| this.open(Page::Settings, w, cx))),
            )
    }

    /// An engine at the bottom of the sidebar. A click shows only what is on it, and another click
    /// shows everything again.
    fn engine_row(&self, id: String, name: String, status: EngineStatus, shown: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity().downgrade();
        let nav: crate::nav::Navigate = Rc::new(move |nav, w, cx| {
            let _ = view.update(cx, |this, cx| this.navigate(nav, w, cx));
        });
        let (state, menu_id, start_id, row_id) = (self.state.clone(), id.clone(), id.clone(), id.clone());
        let stopped = matches!(status, EngineStatus::Stopped(_) | EngineStatus::Error(_));
        let starting = match status {
            EngineStatus::Starting => Some("Starting"),
            EngineStatus::Restarting => Some("Restarting"),
            _ => None,
        };
        let on = shown == Some(id.as_str());
        h_flex()
            .id(SharedString::from(format!("side-{id}")))
            .role(Role::Button)
            .aria_label(format!("Show only {name}"))
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .flex_none()
            .h(px(36.))
            .px(px(10.))
            .gap(px(8.))
            .rounded(px(5.))
            .cursor_pointer()
            .when(on, |d| d.bg(Palette::selected()))
            .when(!on, |d| d.hover(|s| s.bg(Palette::hover())))
            .child(div().flex_1().min_w_0().truncate().child(name.clone()))
            .children(starting.map(|t| div().flex_none().text_size(px(13.)).text_color(Palette::yellow()).child(t)))
            .when(stopped, |d| {
                d.child(
                    // A press here doesn't reach the row.
                    div().flex_none().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(
                        Button::new(SharedString::from(format!("start-{id}")))
                            .outline()
                            .small()
                            .label("Start")
                            .accessibility_label(format!("Start {name}"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.state.update(cx, |s, cx| s.start_engine(&start_id, cx));
                            })),
                    ),
                )
            })
            .child(ui::engine_dot(&status))
            .on_click(cx.listener(move |this, _, w, cx| this.toggle_engine(row_id.clone(), w, cx)))
            .context_menu(move |m, _, cx| engines::menu(state.clone(), nav.clone(), menu_id.clone(), m, cx))
            .into_any_element()
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("workspace")
            .track_focus(&self.focus)
            .key_context("Workspace")
            .size_full()
            .text_size(px(14.))
            .bg(Palette::editor())
            .text_color(Palette::text())
            .on_action(cx.listener(|this, _: &FocusSearch, w, cx| this.focus_search(w, cx)))
            .on_action(cx.listener(|this, _: &GoBack, w, cx| this.go_back(w, cx)))
            .on_action(cx.listener(|this, _: &GoForward, w, cx| this.go_forward(w, cx)))
            .on_action(cx.listener(|this, _: &Reload, _, cx| this.state.update(cx, |s, cx| s.reload(cx))))
            .on_mouse_down(MouseButton::Navigate(NavigationDirection::Back), cx.listener(|this, _, w, cx| this.go_back(w, cx)))
            .on_mouse_down(MouseButton::Navigate(NavigationDirection::Forward), cx.listener(|this, _, w, cx| this.go_forward(w, cx)))
            .child(self.render_title_bar())
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(self.render_sidebar(cx))
                    .child(div().flex_1().min_w_0().h_full().child(self.view.element())),
            )
    }
}
