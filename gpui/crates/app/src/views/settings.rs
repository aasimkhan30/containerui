//! Settings: general behaviour, engines and the terminal.

use containerui_core::engine::EngineKind;
use containerui_core::settings::Settings;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::nav::Nav;
use crate::state::AppState;
use crate::theme::Palette;
use crate::ui;

struct EngineInputs {
    id: String,
    endpoint: Entity<InputState>,
    machine: Entity<InputState>,
    cli: Entity<InputState>,
}

pub struct SettingsView {
    state: Entity<AppState>,
    engines: Vec<EngineInputs>,
    shells: Entity<InputState>,
    scroll: ScrollHandle,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Nav> for SettingsView {}

const SECTIONS: [&str; 3] = ["general", "engines", "terminal"];

impl SettingsView {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = state.read(cx).settings.clone();
        let mut subs = vec![cx.observe(&state, |_, _, cx| cx.notify())];
        let mut engines = vec![];
        for e in &settings.engines {
            let endpoint = cx.new(|cx| InputState::new(window, cx).placeholder("Endpoint").default_value(e.endpoint.clone()));
            let machine = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(if e.kind == EngineKind::DockerWsl { "WSL distro, such as Ubuntu" } else { "Machine (optional)" })
                    .default_value(e.machine.clone())
            });
            let cli = cx.new(|cx| InputState::new(window, cx).placeholder("Found on PATH").default_value(e.cli_path.clone()));
            for input in [&endpoint, &machine, &cli] {
                subs.push(cx.subscribe(input, |this, _, ev: &InputEvent, cx| {
                    if matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                        this.save_inputs(cx);
                    }
                }));
            }
            engines.push(EngineInputs { id: e.id.clone(), endpoint, machine, cli });
        }
        let shells = cx.new(|cx| InputState::new(window, cx).placeholder("bash, sh").default_value(settings.shells.clone()));
        subs.push(cx.subscribe(&shells, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                this.save_inputs(cx);
            }
        }));
        Self { state, engines, shells, scroll: ScrollHandle::new(), _subs: subs }
    }

    pub fn scroll_to(&mut self, section: &str, cx: &mut Context<Self>) {
        if let Some(ix) = SECTIONS.iter().position(|s| *s == section) {
            self.scroll.scroll_to_item(ix);
            cx.notify();
        }
    }

    fn update(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Settings)) {
        let mut s = self.state.read(cx).settings.clone();
        let before = s.clone();
        f(&mut s);
        if s != before {
            self.state.update(cx, |st, cx| st.save_settings(s, cx));
        }
    }

    fn save_inputs(&mut self, cx: &mut Context<Self>) {
        let values: Vec<(String, String, String, String)> = self
            .engines
            .iter()
            .map(|e| (e.id.clone(), e.endpoint.read(cx).value().trim().to_string(), e.machine.read(cx).value().trim().to_string(), e.cli.read(cx).value().trim().to_string()))
            .collect();
        let shells = self.shells.read(cx).value().trim().to_string();
        self.update(cx, move |s| {
            for (id, endpoint, machine, cli) in values {
                if let Some(e) = s.engines.iter_mut().find(|e| e.id == id) {
                    e.endpoint = endpoint;
                    e.machine = machine;
                    e.cli_path = cli;
                }
            }
            s.shells = if shells.is_empty() { "bash, sh".into() } else { shells };
        });
    }

    fn toggle(&self, id: &'static str, label: &'static str, detail: &'static str, on: bool, cx: &mut Context<Self>, set: fn(&mut Settings, bool)) -> impl IntoElement {
        h_flex()
            .gap(px(16.))
            .py(px(10.))
            .border_b_1()
            .border_color(Palette::divider())
            .child(v_flex().flex_1().gap(px(2.)).child(div().child(label)).child(ui::muted(detail).text_size(px(12.))))
            .child(Switch::new(id).checked(on).accessibility_label(label).on_click(cx.listener(move |this, v: &bool, _, cx| {
                let v = *v;
                this.update(cx, |s| set(s, v));
            })))
    }

    fn heading(title: &'static str, detail: &'static str) -> impl IntoElement {
        v_flex().pt(px(24.)).pb(px(6.)).gap(px(2.)).child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(title)).child(ui::muted(detail).text_size(px(12.)))
    }

    fn render_engines(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let settings = s.settings.clone();
        let current = s.current_engine().map(|e| e.id).unwrap_or_default();
        let reachable = s.reachable.clone();
        let running = s.is_running();
        v_flex().gap(px(10.)).children(settings.engines.iter().enumerate().filter_map(|(i, e)| {
            let inputs = self.engines.iter().find(|x| x.id == e.id)?;
            let is_default = settings.default_engine == e.id;
            let is_current = current == e.id;
            let up = if is_current { Some(running) } else { reachable.get(&e.id).copied() };
            let id = e.id.clone();
            let (id1, id2) = (id.clone(), id.clone());
            let enabled = e.enabled;
            let uses_machine = matches!(e.kind, EngineKind::DockerWsl | EngineKind::Podman | EngineKind::Colima);
            Some(
                v_flex()
                    .p(px(14.))
                    .gap(px(10.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(if is_current { Palette::accent().opacity(0.5) } else { Palette::border() })
                    .bg(Palette::panel())
                    .child(
                        h_flex()
                            .gap(px(10.))
                            .child(ui::dot(
                                match up {
                                    Some(true) => Palette::green(),
                                    Some(false) => Palette::faint(),
                                    None => Palette::border(),
                                },
                                8.,
                            ))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(e.name.clone()))
                            .child(ui::muted(match up {
                                Some(true) => "Running",
                                Some(false) => "Not running",
                                None if enabled => "Checking…",
                                None => "Off",
                            }).text_size(px(12.)))
                            .when(is_default, |d| d.child(ui::tag("Default", Palette::selected(), Palette::text())))
                            .when(is_current, |d| d.child(ui::tag("In use", Palette::green_bg(), Palette::green())))
                            .child(div().flex_1())
                            .when(!is_current && enabled, |d| {
                                d.child(Button::new(("use", i)).ghost().small().label("Use now").on_click(cx.listener(move |this, _, _, cx| {
                                    let id = id1.clone();
                                    this.state.update(cx, |s, cx| s.select_engine(&id, cx));
                                })))
                            })
                            .when(!is_default && enabled, |d| {
                                d.child(Button::new(("default", i)).outline().small().label("Make default").on_click(cx.listener(move |this, _, _, cx| {
                                    let id = id2.clone();
                                    this.update(cx, |s| s.default_engine = id);
                                })))
                            })
                            .child(Switch::new(("enabled", i)).checked(enabled).accessibility_label(format!("Use {}", e.name)).on_click(cx.listener(move |this, v: &bool, _, cx| {
                                let (v, id) = (*v, id.clone());
                                this.update(cx, |s| {
                                    if let Some(e) = s.engines.iter_mut().find(|e| e.id == id) {
                                        e.enabled = v;
                                    }
                                });
                            }))),
                    )
                    .when(enabled, |d| {
                        d.child(field("Endpoint", Input::new(&inputs.endpoint).small().into_any_element()))
                            .when(uses_machine, |d| {
                                d.child(field(if e.kind == EngineKind::DockerWsl { "WSL distro" } else { "Machine" }, Input::new(&inputs.machine).small().into_any_element()))
                            })
                            .child(field("Command-line tool", Input::new(&inputs.cli).small().into_any_element()))
                    }),
            )
        }))
    }
}

fn field(label: &'static str, input: AnyElement) -> impl IntoElement {
    h_flex().gap(px(12.)).child(div().w(px(140.)).flex_none().text_color(Palette::muted()).child(label)).child(div().flex_1().child(input))
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx).settings.clone();
        let path = Settings::path().display().to_string();
        div().size_full().bg(Palette::editor()).child(
            v_flex()
                .id("settings")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .child(
                    v_flex()
                        .max_w(px(760.))
                        .px(px(24.))
                        .child(Self::heading("General", "How ContainerUI behaves."))
                        .child(self.toggle("start-engine", "Start the engine when ContainerUI opens", "If the default engine isn't running, start it.", s.start_engine, cx, |s, v| s.start_engine = v))
                        .child(self.toggle(
                            "login",
                            "Open at sign-in",
                            "Start ContainerUI when you sign in to this computer.",
                            s.launch_at_login,
                            cx,
                            |s, v| s.launch_at_login = v,
                        ))
                        .child(self.toggle(
                            "confirm",
                            "Ask before deleting",
                            "Confirm before deleting containers, images, volumes and networks.",
                            s.confirm_destructive,
                            cx,
                            |s, v| s.confirm_destructive = v,
                        ))
                        .child(self.toggle(
                            "notify-exit",
                            "Tell me when a container stops unexpectedly",
                            "Shows a system notification when a container exits with an error.",
                            s.notify_on_exit,
                            cx,
                            |s, v| s.notify_on_exit = v,
                        ))
                        .child(self.toggle("timestamps", "Show timestamps in logs", "New log tabs start with timestamps shown.", s.show_timestamps, cx, |s, v| {
                            s.show_timestamps = v
                        })),
                )
                .child(
                    v_flex()
                        .max_w(px(760.))
                        .px(px(24.))
                        .child(Self::heading("Engines", "Where containers run. Turn on the ones you use."))
                        .child(self.render_engines(cx)),
                )
                .child(
                    v_flex()
                        .max_w(px(760.))
                        .px(px(24.))
                        .pb(px(24.))
                        .child(Self::heading("Terminal", "Opening a shell in a running container."))
                        .child(field("Shells to try", Input::new(&self.shells).small().into_any_element()))
                        .child(ui::muted("Tried in order, separated by commas. The first one the container has is used.").text_size(px(12.)).pt(px(6.)))
                        .child(
                            h_flex()
                                .pt(px(24.))
                                .gap(px(8.))
                                .text_size(px(12.))
                                .text_color(Palette::faint())
                                .child(ui::icon(IconName::FileCog).xsmall())
                                .child(format!("Saved in {path}")),
                        ),
                ),
        )
    }
}
