//! The Engines page: how each engine is doing, and its setup.

use containerui_core::engine::{EngineConfig, EngineKind};
use containerui_core::hub::EngineStatus;
use containerui_core::settings::Settings;
use containerui_core::update::UpdateCheck;
use containerui_core::util::format_size;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Disableable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::confirm::ask;
use crate::nav::Nav;
use crate::state::{AppState, UpdateState};
use crate::theme::Palette;
use crate::ui;

/// An engine's setup, while it is open.
struct Setup {
    id: String,
    machine: Entity<InputState>,
    endpoint: Entity<InputState>,
    cli: Entity<InputState>,
    /// Where it is reached and its tool, which are right as they are for most people.
    advanced: bool,
    _subs: Vec<Subscription>,
}

pub struct EnginesPage {
    state: Entity<AppState>,
    setup: Option<Setup>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Nav> for EnginesPage {}

/// Changes the settings and saves them.
fn change(state: &Entity<AppState>, cx: &mut App, f: impl FnOnce(&mut Settings)) {
    state.update(cx, |s, cx| {
        let mut settings = s.settings.clone();
        f(&mut settings);
        if settings != s.settings {
            s.save_settings(settings, cx);
        }
    });
}

fn change_engine(state: &Entity<AppState>, id: &str, cx: &mut App, f: impl FnOnce(&mut EngineConfig)) {
    change(state, cx, |s| {
        if let Some(e) = s.engines.iter_mut().find(|e| e.id == id) {
            f(e);
        }
    });
}

/// What restarting or updating does to the containers on an engine, when any are running.
fn interrupts(s: &AppState, id: &str) -> Option<&'static str> {
    match s.running_on(id) {
        0 => None,
        1 => Some("The container running on it stops meanwhile."),
        _ => Some("The containers running on it stop meanwhile."),
    }
}

/// Restarts an engine, asking first when that stops containers.
pub fn restart(state: &Entity<AppState>, id: &str, window: &mut Window, cx: &mut App) {
    let s = state.read(cx);
    let (name, why, st, id) = (s.engine_name(id), interrupts(s, id), state.clone(), id.to_string());
    match why {
        None => st.update(cx, |s, cx| s.restart_engine(&id, cx)),
        Some(why) => ask(state, format!("Restart {name}?"), why, "Restart", ButtonVariant::Primary, window, cx, move |_, cx| st.update(cx, |s, cx| s.restart_engine(&id, cx))),
    }
}

fn update(state: &Entity<AppState>, id: &str, window: &mut Window, cx: &mut App) {
    let s = state.read(cx);
    let (name, why, st, id) = (s.engine_name(id), interrupts(s, id), state.clone(), id.to_string());
    match why {
        None => st.update(cx, |s, cx| s.update_engine(&id, cx)),
        Some(why) => ask(state, format!("Update {name}?"), why, "Update", ButtonVariant::Primary, window, cx, move |_, cx| st.update(cx, |s, cx| s.update_engine(&id, cx))),
    }
}

/// The actions for an engine in the sidebar.
pub fn menu(state: Entity<AppState>, nav: crate::nav::Navigate, id: String, menu: PopupMenu, cx: &App) -> PopupMenu {
    let status = state.read(cx).engine(&id).status;
    let (id2, st) = (id.clone(), state);
    menu.item(if status.is_running() {
        PopupMenuItem::new("Restart").icon(ui::icon(IconName::RotateCw)).on_click(move |_, w, cx| restart(&st, &id2, w, cx))
    } else {
        PopupMenuItem::new("Start").icon(ui::icon(IconName::Play)).disabled(status.is_busy()).on_click(move |_, _, cx| st.update(cx, |s, cx| s.start_engine(&id2, cx)))
    })
    .item(PopupMenuItem::new("Set up").icon(ui::icon(IconName::Settings)).on_click(move |_, w, cx| nav(Nav::Engines(Some(id.clone())), w, cx)))
}

impl EnginesPage {
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        let subs = vec![cx.observe(&state, |_, _, cx| cx.notify())];
        Self { state, setup: None, _subs: subs }
    }

    /// Opens an engine's setup, in place of any other.
    pub fn open_setup(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.save_setup(cx);
        let Some(e) = self.state.read(cx).settings.engine(id).cloned() else { return };
        let mut field = |placeholder: &'static str, value: String| cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(value));
        let machine = field(if e.kind == EngineKind::DockerWsl { "Such as Ubuntu" } else { "The default one" }, e.machine.clone());
        let endpoint = field("Address", e.endpoint.clone());
        let cli = field("Found by itself", e.cli_path.clone());
        let subs = [&machine, &endpoint, &cli]
            .map(|input| {
                cx.subscribe(input, |this, _, ev: &InputEvent, cx| {
                    if matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                        this.save_setup(cx);
                    }
                })
            })
            .into();
        self.setup = Some(Setup { id: id.to_string(), machine, endpoint, cli, advanced: false, _subs: subs });
        cx.notify();
    }

    fn save_setup(&mut self, cx: &mut Context<Self>) {
        let Some(setup) = &self.setup else { return };
        let read = |i: &Entity<InputState>| i.read(cx).value().trim().to_string();
        let (machine, endpoint, cli) = (read(&setup.machine), read(&setup.endpoint), read(&setup.cli));
        change_engine(&self.state, &setup.id.clone(), cx, |e| {
            e.machine = machine;
            e.endpoint = endpoint;
            e.cli_path = cli;
        });
    }

    /// How an engine is doing, in a sentence or two, and whether that is a problem.
    fn status(&self, e: &EngineConfig, cx: &App) -> (String, bool) {
        let s = self.state.read(cx);
        let es = s.engine(&e.id);
        if let Some(other) = &es.same_as {
            return (format!("The same Docker as {}, so it's listed there.", s.engine_name(other)), false);
        }
        match &es.status {
            EngineStatus::Connecting => ("Connecting…".into(), false),
            EngineStatus::Starting => ("Starting…".into(), false),
            EngineStatus::Restarting => ("Restarting…".into(), false),
            EngineStatus::Stopped(None) => ("Stopped.".into(), false),
            EngineStatus::Stopped(Some(why)) => (format!("Stopped. {why}"), false),
            EngineStatus::Error(e) => (e.clone(), true),
            EngineStatus::Running => {
                if let Some(why) = &es.load_error {
                    return (format!("Running, but not everything could be read: {why}"), true);
                }
                let running = match s.running_on(&e.id) {
                    0 => "No containers running.".to_string(),
                    1 => "1 container running.".to_string(),
                    n => format!("{n} containers running."),
                };
                let update = match s.update_state(&e.id).filter(|_| s.settings.check_updates || matches!(s.update_state(&e.id), Some(UpdateState::Updating))) {
                    Some(UpdateState::Updating) => "Updating…".to_string(),
                    Some(UpdateState::Checked(UpdateCheck::UpToDate { .. })) => "Up to date.".to_string(),
                    Some(UpdateState::Checked(UpdateCheck::Available { latest, .. })) => format!("Version {latest} is ready."),
                    Some(UpdateState::Checked(UpdateCheck::Manual(how))) => how.clone(),
                    Some(UpdateState::Failed(_)) => "Couldn't check for updates.".to_string(),
                    Some(UpdateState::Checking) | None => String::new(),
                };
                (format!("{running} {update}").trim_end().to_string(), false)
            }
        }
    }

    fn render_engine(&self, e: &EngineConfig, cx: &mut Context<Self>) -> Stateful<Div> {
        let (text, bad) = self.status(e, cx);
        let s = self.state.read(cx);
        let status = s.engine(&e.id).status;
        let has_update = s.update_available(&e.id).is_some();
        let updating = s.update_state(&e.id) == Some(&UpdateState::Updating);
        let busy = updating || matches!(status, EngineStatus::Starting | EngineStatus::Restarting);
        let (st, id) = (self.state.clone(), e.id.clone());
        let button = if updating || (has_update && status.is_running()) {
            Button::new("update").label("Update").on_click(move |_, w, cx| update(&st, &id, w, cx))
        } else if status.is_running() || status == EngineStatus::Restarting {
            Button::new("restart").label("Restart").on_click(move |_, w, cx| restart(&st, &id, w, cx))
        } else {
            Button::new("start").label("Start").on_click(move |_, _, cx| st.update(cx, |s, cx| s.start_engine(&id, cx)))
        };
        let setup = self.setup.as_ref().filter(|x| x.id == e.id);
        let (open, id) = (setup.is_some(), e.id.clone());
        v_flex()
            .id(SharedString::from(format!("engine-{}", e.id)))
            .flex_none()
            .border_t_1()
            .border_color(Palette::divider())
            .child(
                h_flex()
                    .gap(px(14.))
                    .py(px(14.))
                    .child(ui::engine_dot(&status))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(e.name.clone()))
                            .child(ui::hint(text).when(bad, |d| d.text_color(Palette::red_text()))),
                    )
                    .child(button.outline().loading(busy).disabled(busy || status == EngineStatus::Connecting))
                    .child(Button::new("setup").ghost().w(px(72.)).label(if open { "Close" } else { "Set up" }).on_click(cx.listener(move |this, _, w, cx| {
                        if open {
                            this.save_setup(cx);
                            this.setup = None;
                            cx.notify();
                        } else {
                            this.open_setup(&id, w, cx);
                        }
                    }))),
            )
            .children(setup.map(|x| self.render_setup(e, x, cx)))
    }

    fn render_setup(&self, e: &EngineConfig, setup: &Setup, cx: &mut Context<Self>) -> Div {
        let s = self.state.read(cx);
        let info = s.engine(&e.id).info.filter(|_| s.is_running(&e.id)).map(|i| {
            format!("Version {}. {} {}, {} CPUs, {} memory.", i.version, i.os, i.arch, i.cpus, format_size(i.memory))
        });
        let machine = match e.kind {
            EngineKind::DockerWsl => Some("WSL distro"),
            EngineKind::Podman | EngineKind::Colima => Some("Machine"),
            _ => None,
        };
        let for_new = s.settings.engine_for_new().is_some_and(|n| n.id == e.id);
        // With an update to install, the row's button is for that, so restarting is offered here.
        let restart_here = s.is_running(&e.id) && s.update_available(&e.id).is_some();
        let (s1, s2, s3, s4) = (self.state.clone(), self.state.clone(), self.state.clone(), self.state.clone());
        let (i1, i2, i3, i4) = (e.id.clone(), e.id.clone(), e.id.clone(), e.id.clone());
        let advanced = setup.advanced;
        let field = |label: &'static str, input: &Entity<InputState>| {
            v_flex().w(px(460.)).gap(px(6.)).child(ui::hint(label)).child(Input::new(input).aria_label(label))
        };
        v_flex()
            .pl(px(23.))
            .pb(px(20.))
            .gap(px(14.))
            .children(machine.map(|label| field(label, &setup.machine)))
            .child(Checkbox::new("with-app").label("Start with ContainerUI").checked(e.start_with_app).on_click(move |on: &bool, _, cx| {
                change_engine(&s1, &i1, cx, |e| e.start_with_app = *on)
            }))
            // Another engine's box is what turns this one off.
            .child(Checkbox::new("for-new").label("Use for new containers").checked(for_new).disabled(for_new).on_click(move |_: &bool, _, cx| {
                let id = i2.clone();
                change(&s2, cx, |s| s.default_engine = id)
            }))
            .child(
                ui::disclosure("advanced", "More options", advanced)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(s) = &mut this.setup {
                            s.advanced = !s.advanced;
                        }
                        cx.notify();
                    })),
            )
            .when(advanced, |d| d.child(field("Address", &setup.endpoint)).child(field("Command-line tool", &setup.cli)).children(info.map(ui::hint)))
            .child(
                h_flex()
                    .gap(px(8.))
                    .when(restart_here, |d| d.child(Button::new("restart-here").outline().label("Restart").on_click(move |_, w, cx| restart(&s3, &i3, w, cx))))
                    .child(Button::new("turn-off").outline().label("Turn off").tooltip("Takes it out of ContainerUI. The engine itself is left as it is.").on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.setup = None;
                            change_engine(&s4, &i4, cx, |e| e.enabled = false);
                            cx.notify();
                        },
                    ))),
            )
    }

    fn render_add(&self, cx: &mut Context<Self>) -> AnyElement {
        let off: Vec<(String, String)> = self.state.read(cx).settings.engines.iter().filter(|e| !e.enabled).map(|e| (e.id.clone(), e.name.clone())).collect();
        let view = cx.entity().downgrade();
        let add = Button::new("add").outline().label("Add");
        if off.is_empty() {
            return add.disabled(true).tooltip("Every engine ContainerUI knows is here").into_any_element();
        }
        add.dropdown_menu(move |mut menu, _, _| {
            for (id, name) in &off {
                let (view, id) = (view.clone(), id.clone());
                menu = menu.item(PopupMenuItem::new(name.clone()).on_click(move |_, w, cx| {
                    let _ = view.update(cx, |this, cx| {
                        change_engine(&this.state.clone(), &id, cx, |e| e.enabled = true);
                        this.open_setup(&id, w, cx);
                    });
                }));
            }
            menu
        })
        .into_any_element()
    }
}

impl Render for EnginesPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let engines: Vec<EngineConfig> = self.state.read(cx).settings.enabled_engines().cloned().collect();
        ui::page("engines-page").child(
            v_flex()
                .flex_none()
                .max_w(px(780.))
                .child(h_flex().pb(px(18.)).child(ui::title("Engines").flex_1()).child(self.render_add(cx)))
                .when(engines.is_empty(), |d| d.child(ui::muted("None are turned on. Add the one you use.")))
                .children(engines.iter().map(|e| self.render_engine(e, cx)).collect::<Vec<_>>()),
        )
    }
}
