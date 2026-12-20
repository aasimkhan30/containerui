//! Engines: the explorer's menu for one, and the page an engine opens in, where it is set up.

use containerui_core::engine::{EngineConfig, EngineKind};
use containerui_core::hub::EngineStatus;
use containerui_core::settings::Settings;
use containerui_core::util::format_size;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::nav::Nav;
use crate::state::AppState;
use crate::theme::Palette;
use crate::ui;

/// How an engine is doing, as a dot colour and a word or two.
pub fn status(s: &AppState, e: &EngineConfig) -> (Hsla, String) {
    let current = s.current_engine().is_some_and(|c| c.id == e.id);
    if current {
        let color = match &s.status {
            EngineStatus::Running => Palette::green(),
            EngineStatus::Connecting | EngineStatus::Starting | EngineStatus::Restarting => Palette::yellow(),
            EngineStatus::Stopped(_) => Palette::faint(),
            EngineStatus::Error(_) => Palette::red(),
        };
        return (color, s.status.label().to_string());
    }
    match (e.enabled, s.reachable.get(&e.id).copied()) {
        (false, _) => (Palette::border(), "Off".into()),
        (true, Some(true)) => (Palette::green(), "Running".into()),
        (true, Some(false)) => (Palette::faint(), "Not running".into()),
        (true, None) => (Palette::border(), "Checking…".into()),
    }
}

/// Changes one engine's settings and saves them.
fn change(state: &Entity<AppState>, cx: &mut App, f: impl FnOnce(&mut Settings)) {
    state.update(cx, |s, cx| {
        let mut settings = s.settings.clone();
        f(&mut settings);
        if settings != s.settings {
            s.save_settings(settings, cx);
        }
    });
}

fn set_enabled(state: &Entity<AppState>, id: &str, on: bool, cx: &mut App) {
    let key = id.to_string();
    change(state, cx, move |s| {
        if let Some(e) = s.engines.iter_mut().find(|e| e.id == key) {
            e.enabled = on;
        }
    });
}

fn make_default(state: &Entity<AppState>, id: &str, cx: &mut App) {
    let key = id.to_string();
    change(state, cx, move |s| s.default_engine = key);
}

/// The actions for one engine, shown on its explorer row.
pub fn menu(state: Entity<AppState>, engine: EngineConfig, menu: PopupMenu, cx: &App) -> PopupMenu {
    let s = state.read(cx);
    let current = s.current_engine().is_some_and(|c| c.id == engine.id);
    let running = s.is_running();
    let is_default = s.settings.default_engine == engine.id;
    let (s1, s2, s3, s4) = (state.clone(), state.clone(), state.clone(), state);
    let (id1, id2, id3) = (engine.id.clone(), engine.id.clone(), engine.id.clone());
    let on = engine.enabled;
    // Only the engine in use can be started or restarted; any other one is switched to first.
    let menu = if !current {
        menu.item(PopupMenuItem::new("Use now").disabled(!on).on_click(move |_, _, cx| s1.update(cx, |s, cx| s.select_engine(&id1, cx))))
    } else if running {
        menu.item(PopupMenuItem::new("Restart").icon(ui::icon(IconName::RotateCw)).on_click(move |_, _, cx| s2.update(cx, |s, cx| s.restart_engine(cx))))
    } else {
        menu.item(PopupMenuItem::new("Start").icon(ui::icon(IconName::Play)).on_click(move |_, _, cx| s2.update(cx, |s, cx| s.start_engine(cx))))
    };
    menu.item(PopupMenuItem::new("Make default").disabled(is_default || !on).on_click(move |_, _, cx| make_default(&s3, &id2, cx)))
        .separator()
        .item(PopupMenuItem::new(if on { "Turn off" } else { "Turn on" }).on_click(move |_, _, cx| set_enabled(&s4, &id3, !on, cx)))
}

/// The tab an engine opens in: how it is doing, what it runs on, and where ContainerUI finds it.
pub struct EnginePage {
    state: Entity<AppState>,
    id: String,
    endpoint: Entity<InputState>,
    machine: Entity<InputState>,
    cli: Entity<InputState>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Nav> for EnginePage {}

impl EnginePage {
    pub fn new(state: Entity<AppState>, id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let e = state.read(cx).settings.engines.iter().find(|e| e.id == id).cloned().unwrap_or_default();
        let endpoint = cx.new(|cx| InputState::new(window, cx).placeholder("Endpoint").default_value(e.endpoint.clone()));
        let machine = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(if e.kind == EngineKind::DockerWsl { "WSL distro, such as Ubuntu" } else { "Machine (optional)" })
                .default_value(e.machine.clone())
        });
        let cli = cx.new(|cx| InputState::new(window, cx).placeholder("Found on PATH").default_value(e.cli_path.clone()));
        let mut subs = vec![cx.observe(&state, |_, _, cx| cx.notify())];
        for input in [&endpoint, &machine, &cli] {
            subs.push(cx.subscribe(input, |this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    this.save_inputs(cx);
                }
            }));
        }
        Self { state, id, endpoint, machine, cli, _subs: subs }
    }

    fn save_inputs(&mut self, cx: &mut Context<Self>) {
        let endpoint = self.endpoint.read(cx).value().trim().to_string();
        let machine = self.machine.read(cx).value().trim().to_string();
        let cli = self.cli.read(cx).value().trim().to_string();
        let id = self.id.clone();
        change(&self.state, cx, move |s| {
            if let Some(e) = s.engines.iter_mut().find(|e| e.id == id) {
                e.endpoint = endpoint;
                e.machine = machine;
                e.cli_path = cli;
            }
        });
    }
}

fn field(label: &'static str, input: AnyElement) -> impl IntoElement {
    h_flex().max_w(px(640.)).gap(px(12.)).child(div().w(px(150.)).flex_none().text_color(Palette::muted()).child(label)).child(div().flex_1().child(input))
}

impl Render for EnginePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let Some(e) = s.settings.engines.iter().find(|e| e.id == self.id).cloned() else {
            return ui::empty("This engine is gone", None).into_any_element();
        };
        let current = s.current_engine().is_some_and(|c| c.id == e.id);
        let running = current && s.is_running();
        let is_default = s.settings.default_engine == e.id;
        let (color, label) = status(s, &e);
        let problem = match (&s.status, current) {
            (EngineStatus::Stopped(Some(why)), true) | (EngineStatus::Error(why), true) => Some(why.clone()),
            _ => None,
        };
        let info = if running { s.info.clone() } else { None };
        let uses_machine = matches!(e.kind, EngineKind::DockerWsl | EngineKind::Podman | EngineKind::Colima);
        let (st1, st2, st3, st4, st5) = (self.state.clone(), self.state.clone(), self.state.clone(), self.state.clone(), self.state.clone());
        let (id1, id2, id3) = (e.id.clone(), e.id.clone(), e.id.clone());

        ui::detail_page("engine-page")
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(ui::detail_title(e.name.clone()))
                    .when(is_default, |d| d.child(ui::tag("Default", Palette::selected(), Palette::text())))
                    .when(current, |d| d.child(ui::tag("In use", Palette::green_bg(), Palette::green()))),
            )
            .child(h_flex().gap(px(6.)).child(ui::dot(color, 8.)).child(ui::muted(if e.name == e.kind.label() { label } else { format!("{} · {label}", e.kind.label()) })))
            .child(
                h_flex()
                    .gap(px(6.))
                    .pt(px(12.))
                    .when(!current && e.enabled, |d| {
                        d.child(Button::new("eng-use").primary().small().label("Use now").on_click(move |_, _, cx| {
                            st1.update(cx, |s, cx| s.select_engine(&id1, cx))
                        }))
                    })
                    .when(current && !running, |d| {
                        d.child(Button::new("eng-start").primary().small().icon(ui::icon(IconName::Play)).label("Start").on_click(move |_, _, cx| {
                            st2.update(cx, |s, cx| s.start_engine(cx))
                        }))
                    })
                    .when(running, |d| {
                        d.child(Button::new("eng-restart").outline().small().icon(ui::icon(IconName::RotateCw)).label("Restart").on_click(move |_, _, cx| {
                            st5.update(cx, |s, cx| s.restart_engine(cx))
                        }))
                    })
                    .when(!is_default && e.enabled, |d| {
                        d.child(Button::new("eng-default").outline().small().label("Make default").on_click(move |_, _, cx| make_default(&st3, &id2, cx)))
                    }),
            )
            .when_some(problem, |d, why| d.child(div().pt(px(10.)).max_w(px(640.)).text_color(Palette::red_text()).child(why)))
            .when_some(info, |d, i| {
                d.child(ui::detail_section("ENGINE")).child(ui::details(
                    vec![
                        ("Version", ui::text_value(i.version.clone())),
                        ("API version", ui::text_value(i.api_version.clone())),
                        ("Runs on", ui::text_value(format!("{} {}", i.os, i.arch))),
                        ("CPUs", ui::text_value(i.cpus.to_string())),
                        ("Memory", ui::text_value(format_size(i.memory))),
                    ],
                    150.,
                ))
            })
            .child(ui::detail_section("SETUP"))
            .child(
                h_flex()
                    .max_w(px(640.))
                    .gap(px(16.))
                    .pb(px(10.))
                    .child(v_flex().flex_1().gap(px(2.)).child("Turned on").child(ui::muted("Engines that are off aren't offered or checked.").text_size(px(12.))))
                    .child(Switch::new("eng-enabled").checked(e.enabled).accessibility_label(format!("Use {}", e.name)).on_click(move |v: &bool, _, cx| {
                        set_enabled(&st4, &id3, *v, cx)
                    })),
            )
            .when(e.enabled, |d| {
                d.child(
                    v_flex()
                        .gap(px(10.))
                        .child(field("Endpoint", Input::new(&self.endpoint).small().into_any_element()))
                        .when(uses_machine, |d| {
                            d.child(field(if e.kind == EngineKind::DockerWsl { "WSL distro" } else { "Machine" }, Input::new(&self.machine).small().into_any_element()))
                        })
                        .child(field("Command-line tool", Input::new(&self.cli).small().into_any_element())),
                )
            })
            .into_any_element()
    }
}
