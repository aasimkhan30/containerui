//! Running a new container from an image.

use std::collections::{HashMap, HashSet};

use containerui_core::api;
use containerui_core::model::{PortBinding, RunRequest, VolumeBinding};
use containerui_core::util::{is_secret_name, split_command};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::nav::{Nav, RunPrefill};
use crate::state::{AppState, Lists, Tone};
use crate::theme::Palette;
use crate::ui;

/// Asks the window to close the Run tab.
pub struct Close;

struct PortRow {
    host: Entity<InputState>,
    container: Entity<InputState>,
    udp: bool,
    /// Why the host port differs from the one asked for.
    note: Option<String>,
}

struct EnvRow {
    key: Entity<InputState>,
    value: Entity<InputState>,
}

struct VolumeRow {
    source: Entity<InputState>,
    target: Entity<InputState>,
    read_only: bool,
}

const RESTART: [(&str, &str); 4] = [("no", "Never"), ("on-failure", "On failure"), ("unless-stopped", "Unless stopped"), ("always", "Always")];

pub struct RunView {
    state: Entity<AppState>,
    image: Entity<InputState>,
    name: Entity<InputState>,
    command: Entity<InputState>,
    ports: Vec<PortRow>,
    env: Vec<EnvRow>,
    volumes: Vec<VolumeRow>,
    network: String,
    restart: &'static str,
    start: bool,
    auto_remove: bool,
    advanced: bool,
    running: bool,
    error: Option<String>,
    /// The image whose ports were last filled in.
    inspected: Option<String>,
    _subs: Vec<Subscription>,
    _task: Option<Task<()>>,
}

impl EventEmitter<Nav> for RunView {}
impl EventEmitter<Close> for RunView {}

impl RunView {
    pub fn new(state: Entity<AppState>, prefill: RunPrefill, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let image = cx.new(|cx| InputState::new(window, cx).placeholder("Image, such as nginx:latest").default_value(prefill.image.clone().unwrap_or_default()));
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Leave empty for a generated name").default_value(prefill.name.clone().unwrap_or_default()));
        let command = cx.new(|cx| InputState::new(window, cx).placeholder("Use the image's command"));
        let subs = vec![
            cx.subscribe_in(&image, window, |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Blur | InputEvent::PressEnter { .. } => this.inspect_image(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }),
            cx.subscribe(&name, |_, _, ev: &InputEvent, cx| {
                if let InputEvent::Change = ev {
                    cx.notify()
                }
            }),
            cx.subscribe(&command, |_, _, ev: &InputEvent, cx| {
                if let InputEvent::Change = ev {
                    cx.notify()
                }
            }),
        ];
        let mut this = Self {
            state,
            image,
            name,
            command,
            ports: vec![],
            env: vec![],
            volumes: vec![],
            network: String::new(),
            restart: "no",
            start: true,
            auto_remove: false,
            advanced: false,
            running: false,
            error: None,
            inspected: None,
            _subs: subs,
            _task: None,
        };
        if prefill.image.is_some() {
            this.inspect_image(window, cx);
        } else {
            this.image.update(cx, |i, cx| i.focus(window, cx));
        }
        this
    }

    fn input(&mut self, placeholder: &'static str, value: String, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let i = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(value));
        self._subs.push(cx.subscribe(&i, |_, _, ev: &InputEvent, cx| {
            if let InputEvent::Change = ev {
                cx.notify()
            }
        }));
        i
    }

    /// Host ports other containers publish, with who holds each. Stopped containers count too:
    /// they would clash when started again.
    fn taken_ports(&self, cx: &App) -> HashMap<u16, String> {
        let mut out = HashMap::new();
        let mut containers: Vec<_> = self.state.read(cx).containers.iter().collect();
        // Running containers last, so they win when two hold the same port.
        containers.sort_by_key(|c| c.is_running());
        for c in containers {
            for p in &c.ports {
                if let Some(port) = p.public {
                    out.insert(port, c.name.clone());
                }
            }
        }
        out
    }

    /// The port itself when it's free, or the next free one with a note saying why.
    fn pick_port(&self, wanted: u16, also_taken: &HashSet<u16>, cx: &App) -> (u16, Option<String>) {
        let taken = self.taken_ports(cx);
        if !taken.contains_key(&wanted) && !also_taken.contains(&wanted) {
            return (wanted, None);
        }
        let mut p = wanted.saturating_add(1);
        while (taken.contains_key(&p) || also_taken.contains(&p)) && p < u16::MAX {
            p += 1;
        }
        let who = taken.get(&wanted).cloned().unwrap_or_else(|| "another port in this form".into());
        (p, Some(format!("{wanted} is taken by {who}, so {p} was picked.")))
    }

    fn add_port(&mut self, host: String, container: String, udp: bool, note: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.input("Host", host, window, cx);
        let container = self.input("Container", container, window, cx);
        self.ports.push(PortRow { host, container, udp, note });
        cx.notify();
    }

    fn add_env(&mut self, key: String, value: String, window: &mut Window, cx: &mut Context<Self>) {
        let secret = is_secret_name(&key);
        let k = self.input("NAME", key, window, cx);
        let v = cx.new(|cx| InputState::new(window, cx).placeholder("value").default_value(value).masked(secret));
        self._subs.push(cx.subscribe(&v, |_, _, ev: &InputEvent, cx| {
            if let InputEvent::Change = ev {
                cx.notify()
            }
        }));
        // Hide the value as it's typed when the name looks like a password.
        let value_input = v.clone();
        self._subs.push(cx.subscribe_in(&k, window, move |_, key, ev: &InputEvent, window, cx| {
            if let InputEvent::Change = ev {
                let secret = is_secret_name(&key.read(cx).value());
                value_input.update(cx, |v, cx| v.set_masked(secret, window, cx));
                cx.notify();
            }
        }));
        self.env.push(EnvRow { key: k, value: v });
        cx.notify();
    }

    fn add_volume(&mut self, source: String, target: String, window: &mut Window, cx: &mut Context<Self>) {
        let source = self.input("Volume name or folder", source, window, cx);
        let target = self.input("Path in the container", target, window, cx);
        self.volumes.push(VolumeRow { source, target, read_only: false });
        cx.notify();
    }

    /// Fills in the image's ports when it's on this computer and none were entered yet.
    fn inspect_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reference = self.image.read(cx).value().trim().to_string();
        if reference.is_empty() || self.inspected.as_deref() == Some(reference.as_str()) {
            return;
        }
        self.inspected = Some(reference.clone());
        let Some(docker) = self.state.read(cx).hub.docker() else { return };
        self._task = Some(cx.spawn_in(window, async move |this, cx| {
            let r = containerui_core::run(async move { api::inspect_image(&docker, &reference).await }).await;
            let Ok(details) = r else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                if this.ports.iter().any(|p| !p.container.read(cx).value().is_empty()) {
                    return;
                }
                this.ports.clear();
                let mut used = HashSet::new();
                for spec in &details.exposed_ports {
                    let (port, proto) = spec.split_once('/').unwrap_or((spec.as_str(), "tcp"));
                    let Ok(p) = port.parse::<u16>() else { continue };
                    let (host, note) = this.pick_port(p, &used, cx);
                    used.insert(host);
                    this.add_port(host.to_string(), p.to_string(), proto == "udp", note, window, cx);
                }
                cx.notify();
            });
        }));
    }

    fn request(&self, cx: &App) -> Result<RunRequest, String> {
        let image = self.image.read(cx).value().trim().to_string();
        if image.is_empty() {
            return Err("Choose an image to run.".into());
        }
        let mut ports = vec![];
        for p in &self.ports {
            let host = p.host.read(cx).value().trim().to_string();
            let container = p.container.read(cx).value().trim().to_string();
            if host.is_empty() && container.is_empty() {
                continue;
            }
            if container.parse::<u16>().is_err() {
                return Err(format!("“{container}” isn't a port number."));
            }
            if !host.is_empty() && host.parse::<u16>().is_err() {
                return Err(format!("“{host}” isn't a port number."));
            }
            ports.push(PortBinding { host, container, udp: p.udp });
        }
        let mut env = vec![];
        for e in &self.env {
            let k = e.key.read(cx).value().trim().to_string();
            if k.is_empty() {
                continue;
            }
            env.push((k, e.value.read(cx).value().to_string()));
        }
        let mut volumes = vec![];
        for v in &self.volumes {
            let source = v.source.read(cx).value().trim().to_string();
            let target = v.target.read(cx).value().trim().to_string();
            if source.is_empty() && target.is_empty() {
                continue;
            }
            if source.is_empty() || !target.starts_with('/') {
                return Err("Each volume needs a source and an absolute path in the container.".into());
            }
            volumes.push(VolumeBinding { source, target, read_only: v.read_only });
        }
        Ok(RunRequest {
            image,
            name: self.name.read(cx).value().trim().to_string(),
            ports,
            volumes,
            env,
            network: self.network.clone(),
            restart: self.restart.to_string(),
            command: self.command.read(cx).value().trim().to_string(),
            auto_remove: self.auto_remove,
            start: self.start,
        })
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        let req = match self.request(cx) {
            Ok(r) => r,
            Err(e) => {
                self.error = Some(e);
                cx.notify();
                return;
            }
        };
        if !req.command.is_empty() && split_command(&req.command).is_empty() {
            self.error = Some("The command couldn't be read.".into());
            cx.notify();
            return;
        }
        let s = self.state.read(cx);
        let (Some(docker), Some(engine)) = (s.hub.docker(), s.current_engine()) else {
            self.error = Some("The engine isn't running.".into());
            cx.notify();
            return;
        };
        self.running = true;
        self.error = None;
        cx.notify();
        let image = req.image.clone();
        let start = req.start;
        let title = if start { format!("Running {image}") } else { format!("Creating a container from {image}") };
        let (job, progress) = self.state.update(cx, |s, cx| s.start_job(title, cx));
        let state = self.state.clone();
        // Detached, so closing this tab doesn't leave the task in Tasks running forever.
        cx.spawn(async move |this, cx| {
            let r = containerui_core::run(async move {
                api::run_container(&docker, &req, move |p| engine.host_path_for_engine(p), move |p| progress.set(format!("Pulling: {}", p.summary()), p.fraction())).await
            })
            .await;
            state.update(cx, |s, cx| {
                s.finish_job(job, r.as_ref().map(|_| ()).map_err(|e| e.to_string()), cx);
                if r.is_ok() {
                    s.notify(Tone::Success, if start { format!("Started a container from {image}.") } else { format!("Created a container from {image}.") }, cx);
                    s.refresh(Lists::ALL, cx);
                }
            });
            let _ = this.update(cx, |this, cx| {
                this.running = false;
                match r {
                    Ok(id) => {
                        cx.emit(Nav::OpenContainer(id, None));
                        cx.emit(Close);
                    }
                    Err(e) => this.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn section(title: &'static str, hint: Option<&'static str>, add: Option<Button>) -> Div {
        h_flex()
            .pt(px(18.))
            .pb(px(8.))
            .gap(px(8.))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .when_some(hint, |d, h| d.child(ui::muted(h).text_size(px(12.))))
            .child(div().flex_1())
            .when_some(add, |d, b| d.child(b))
    }

    fn render_image_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let images: Vec<String> = {
            let mut seen = HashSet::new();
            self.state.read(cx).images.iter().filter(|i| !i.is_dangling()).map(|i| i.reference()).filter(|r| seen.insert(r.clone())).collect()
        };
        let view = cx.entity().downgrade();
        h_flex()
            .gap(px(10.))
            .p(px(12.))
            .rounded(px(6.))
            .border_1()
            .border_color(Palette::border())
            .bg(Palette::panel())
            .child(div().size(px(32.)).flex_none().rounded(px(6.)).bg(Palette::selected()).flex().items_center().justify_center().child(ui::icon(IconName::Layers).text_color(Palette::accent())))
            .child(v_flex().flex_1().min_w_0().gap(px(4.)).child(ui::caps("IMAGE")).child(Input::new(&self.image).small().aria_label("Image")))
            .child(
                Button::new("pick-image")
                    .outline()
                    .small()
                    .label("Change")
                    .dropdown_caret(true)
                    .disabled(images.is_empty())
                    .dropdown_menu(move |mut menu, _, _| {
                        menu = menu.max_h(px(360.)).scrollable(true).label("Images on this engine");
                        for r in &images {
                            let (v, r2) = (view.clone(), r.clone());
                            menu = menu.item(PopupMenuItem::new(r.clone()).on_click(move |_, w, cx| {
                                let _ = v.update(cx, |this, cx| {
                                    this.image.update(cx, |i, cx| i.set_value(r2.clone(), w, cx));
                                    this.ports.clear();
                                    this.inspected = None;
                                    this.inspect_image(w, cx);
                                    cx.notify();
                                });
                            }));
                        }
                        menu
                    }),
            )
    }

    fn render_ports(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let add = ui::icon_button("add-port", IconName::Plus, "Add a port").label("Add").on_click(cx.listener(|this, _, w, cx| {
            let used: HashSet<u16> = this.ports.iter().filter_map(|p| p.host.read(cx).value().parse().ok()).collect();
            let (p, note) = this.pick_port(8080, &used, cx);
            this.add_port(p.to_string(), String::new(), false, note, w, cx);
        }));
        let taken = self.taken_ports(cx);
        v_flex()
            .child(Self::section("Ports", Some("host → container"), Some(add)))
            .when(self.ports.is_empty(), |d| d.child(ui::muted("No ports. The container can't be reached from this computer.").text_size(px(12.))))
            .children(self.ports.iter().enumerate().map(|(i, p)| {
                let host: Option<u16> = p.host.read(cx).value().parse().ok();
                let clash = host.and_then(|h| taken.get(&h).cloned());
                v_flex()
                    .gap(px(4.))
                    .pb(px(6.))
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .child(div().w(px(110.)).child(Input::new(&p.host).small().aria_label("Host port")))
                            .child(ui::icon(IconName::ArrowRight).small().text_color(Palette::faint()))
                            .child(div().w(px(110.)).child(Input::new(&p.container).small().aria_label("Container port")))
                            .child(
                                Checkbox::new(("udp", i)).label("UDP").checked(p.udp).on_click(cx.listener(move |this, v: &bool, _, cx| {
                                    this.ports[i].udp = *v;
                                    cx.notify();
                                })),
                            )
                            .child(div().flex_1())
                            .child(ui::icon_button(("rm-port", i), IconName::X, "Remove").on_click(cx.listener(move |this, _, _, cx| {
                                this.ports.remove(i);
                                cx.notify();
                            }))),
                    )
                    .when_some(clash.map(|who| format!("{} is also published by {who}.", host.unwrap_or(0))).or(p.note.clone()), |d, note| {
                        d.child(
                            h_flex()
                                .gap(px(6.))
                                .text_size(px(12.))
                                .text_color(if clash_is_live(&taken, host) { Palette::yellow() } else { Palette::muted() })
                                .child(ui::icon(IconName::Info).xsmall())
                                .child(note),
                        )
                    })
            }))
    }

    fn render_env(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let add = ui::icon_button("add-env", IconName::Plus, "Add a variable").label("Add").on_click(cx.listener(|this, _, w, cx| {
            this.add_env(String::new(), String::new(), w, cx);
        }));
        v_flex()
            .child(Self::section("Environment", None, Some(add)))
            .when(self.env.is_empty(), |d| d.child(ui::muted("No variables.").text_size(px(12.))))
            .children(self.env.iter().enumerate().map(|(i, e)| {
                h_flex()
                    .gap(px(8.))
                    .pb(px(6.))
                    .child(div().w(px(220.)).child(Input::new(&e.key).small().aria_label("Variable name")))
                    .child(div().text_color(Palette::faint()).child("="))
                    .child(div().flex_1().child(Input::new(&e.value).small().aria_label("Value").when(is_secret_name(&e.key.read(cx).value()), |i| i.mask_toggle())))
                    .child(ui::icon_button(("rm-env", i), IconName::X, "Remove").on_click(cx.listener(move |this, _, _, cx| {
                        this.env.remove(i);
                        cx.notify();
                    })))
            }))
    }

    fn render_volumes(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let add = ui::icon_button("add-volume", IconName::Plus, "Add a volume").label("Add").on_click(cx.listener(|this, _, w, cx| {
            this.add_volume(String::new(), String::new(), w, cx);
        }));
        let volumes: Vec<String> = self.state.read(cx).volumes.iter().filter(|v| !v.is_anonymous()).map(|v| v.name.clone()).collect();
        v_flex()
            .child(Self::section("Volumes", None, Some(add)))
            .when(self.volumes.is_empty(), |d| d.child(ui::muted("No volumes. Data is lost when the container is removed.").text_size(px(12.))))
            .children(self.volumes.iter().enumerate().map(|(i, v)| {
                let names = volumes.clone();
                let view = cx.entity().downgrade();
                h_flex()
                    .gap(px(8.))
                    .pb(px(6.))
                    .child(div().flex_1().child(Input::new(&v.source).small().aria_label("Volume or folder")))
                    .child(
                        Button::new(("pick-src", i))
                            .ghost()
                            .small()
                            .icon(ui::icon(IconName::ChevronDown))
                            .tooltip("Pick a volume or folder")
                            .dropdown_menu(move |mut menu, _, _| {
                                let v0 = view.clone();
                                menu = menu.item(PopupMenuItem::new("Folder on this computer…").icon(ui::icon(IconName::FolderOpen)).on_click(move |_, w, cx| {
                                    let v0 = v0.clone();
                                    let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Mount".into()) });
                                    w.spawn(cx, async move |cx| {
                                        let Ok(Ok(Some(mut p))) = rx.await else { return };
                                        if p.is_empty() {
                                            return;
                                        }
                                        let path = p.remove(0).display().to_string();
                                        let _ = v0.update_in(cx, |this, w, cx| {
                                            if let Some(row) = this.volumes.get(i) {
                                                row.source.update(cx, |s, cx| s.set_value(path, w, cx));
                                            }
                                        });
                                    })
                                    .detach();
                                }));
                                if !names.is_empty() {
                                    menu = menu.separator().label("Volumes");
                                }
                                for n in &names {
                                    let (v1, n2) = (view.clone(), n.clone());
                                    menu = menu.item(PopupMenuItem::new(n.clone()).icon(ui::icon(IconName::Database)).on_click(move |_, w, cx| {
                                        let _ = v1.update(cx, |this, cx| {
                                            if let Some(row) = this.volumes.get(i) {
                                                row.source.update(cx, |s, cx| s.set_value(n2.clone(), w, cx));
                                            }
                                        });
                                    }));
                                }
                                menu
                            }),
                    )
                    .child(ui::icon(IconName::ArrowRight).small().text_color(Palette::faint()))
                    .child(div().flex_1().child(Input::new(&v.target).small().aria_label("Path in the container")))
                    .child(Checkbox::new(("ro", i)).label("Read-only").checked(v.read_only).on_click(cx.listener(move |this, c: &bool, _, cx| {
                        this.volumes[i].read_only = *c;
                        cx.notify();
                    })))
                    .child(ui::icon_button(("rm-vol", i), IconName::X, "Remove").on_click(cx.listener(move |this, _, _, cx| {
                        this.volumes.remove(i);
                        cx.notify();
                    })))
            }))
    }

    fn render_advanced(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let networks: Vec<String> = self.state.read(cx).networks.iter().map(|n| n.name.clone()).collect();
        let view = cx.entity().downgrade();
        let current = if self.network.is_empty() { "Default (bridge)".to_string() } else { self.network.clone() };
        v_flex()
            .pt(px(14.))
            .child(
                h_flex()
                    .id("advanced")
                    .gap(px(6.))
                    .cursor_pointer()
                    .text_color(Palette::muted())
                    .hover(|s| s.text_color(Palette::text()))
                    .child(ui::icon(if self.advanced { IconName::ChevronDown } else { IconName::ChevronRight }).small())
                    .child("Advanced: network, command, restart policy")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.advanced = !this.advanced;
                        cx.notify();
                    })),
            )
            .when(self.advanced, |d| {
                d.child(
                    v_flex()
                        .pt(px(10.))
                        .pl(px(20.))
                        .gap(px(12.))
                        .child(
                            h_flex().gap(px(12.)).child(div().w(px(110.)).text_color(Palette::muted()).child("Network")).child(
                                Button::new("network").outline().small().label(current).dropdown_caret(true).dropdown_menu(move |mut menu, _, _| {
                                    let v0 = view.clone();
                                    menu = menu.item(PopupMenuItem::new("Default (bridge)").on_click(move |_, _, cx| {
                                        let _ = v0.update(cx, |this, cx| {
                                            this.network.clear();
                                            cx.notify();
                                        });
                                    }));
                                    for n in &networks {
                                        let (v, n2) = (view.clone(), n.clone());
                                        menu = menu.item(PopupMenuItem::new(n.clone()).on_click(move |_, _, cx| {
                                            let _ = v.update(cx, |this, cx| {
                                                this.network = n2.clone();
                                                cx.notify();
                                            });
                                        }));
                                    }
                                    menu
                                }),
                            ),
                        )
                        .child(
                            h_flex()
                                .gap(px(12.))
                                .child(div().w(px(110.)).text_color(Palette::muted()).child("Command"))
                                .child(div().flex_1().child(Input::new(&self.command).small().aria_label("Command"))),
                        )
                        .child(
                            h_flex().gap(px(12.)).child(div().w(px(110.)).text_color(Palette::muted()).child("Restart")).child(ui::segmented(
                                "restart",
                                &RESTART.map(|(v, l)| (v, l)),
                                self.restart,
                                {
                                    let view = cx.entity().downgrade();
                                    move |v, _, cx| {
                                        let _ = view.update(cx, |this, cx| {
                                            this.restart = v;
                                            cx.notify();
                                        });
                                    }
                                },
                            )),
                        ),
                )
            })
    }
}

fn clash_is_live(taken: &HashMap<u16, String>, host: Option<u16>) -> bool {
    host.map(|h| taken.contains_key(&h)).unwrap_or(false)
}

impl Render for RunView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cli = self.state.read(cx).current_engine().map(|e| e.kind.cli()).unwrap_or("docker");
        let preview = self.request(cx).map(|r| r.preview(cli));
        let mono = cx.theme().mono_font_family.clone();
        let can_run = !self.image.read(cx).value().trim().is_empty() && !self.running;
        v_flex()
            .size_full()
            .bg(Palette::editor())
            .child(
                v_flex()
                    .id("run-form")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(px(760.))
                            .px(px(24.))
                            .py(px(18.))
                            .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).pb(px(14.)).child("Run a container"))
                            .child(self.render_image_card(cx))
                            .child(
                                h_flex()
                                    .pt(px(14.))
                                    .gap(px(12.))
                                    .child(div().w(px(110.)).text_color(Palette::muted()).child("Name"))
                                    .child(div().flex_1().child(Input::new(&self.name).small().aria_label("Container name"))),
                            )
                            .child(self.render_ports(cx))
                            .child(self.render_env(cx))
                            .child(self.render_volumes(cx))
                            .child(
                                v_flex()
                                    .pt(px(18.))
                                    .gap(px(8.))
                                    .child(Checkbox::new("start").label("Start after creating").checked(self.start).on_click(cx.listener(|this, v: &bool, _, cx| {
                                        this.start = *v;
                                        cx.notify();
                                    })))
                                    .child(Checkbox::new("rm").label("Remove when stopped").checked(self.auto_remove).on_click(cx.listener(|this, v: &bool, _, cx| {
                                        this.auto_remove = *v;
                                        cx.notify();
                                    }))),
                            )
                            .child(self.render_advanced(cx))
                            .child(Self::section("Command preview", None, None))
                            .child(
                                div()
                                    .p(px(10.))
                                    .rounded(px(4.))
                                    .bg(Palette::code())
                                    .border_1()
                                    .border_color(Palette::divider())
                                    .font_family(mono)
                                    .text_size(px(12.))
                                    .text_color(Palette::text2())
                                    .child(match &preview {
                                        Ok(p) => p.clone(),
                                        Err(e) => e.clone(),
                                    }),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .flex_none()
                    .px(px(24.))
                    .py(px(10.))
                    .gap(px(8.))
                    .border_t_1()
                    .border_color(Palette::border())
                    .bg(Palette::panel())
                    .when_some(self.error.clone(), |d, e| d.child(h_flex().gap(px(6.)).text_color(Palette::red_text()).child(ui::icon(IconName::CircleAlert).small()).child(e)))
                    .child(div().flex_1())
                    .child(Button::new("cancel").ghost().label("Cancel").on_click(cx.listener(|_, _, _, cx| cx.emit(Close))))
                    .child(
                        Button::new("run-submit")
                            .primary()
                            .icon(ui::icon(IconName::Play))
                            .label(if self.start { "Run" } else { "Create" })
                            .loading(self.running)
                            .disabled(!can_run)
                            .on_click(cx.listener(|this, _, _, cx| this.run(cx))),
                    ),
            )
    }
}
