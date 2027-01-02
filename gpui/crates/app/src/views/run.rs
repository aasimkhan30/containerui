//! Running a new container from an image.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use containerui_core::api;
use containerui_core::model::{Key, PortBinding, RunRequest, VolumeBinding};
use containerui_core::ports::{self, Holder};
use containerui_core::suggest::{self, HubRepository, Query};
use containerui_core::util::{is_secret_name, split_command};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::nav::RunPrefill;
use crate::search::{marked, words};
use crate::state::{AppState, Lists, Tone};
use crate::theme::Palette;
use crate::ui;

/// Tells the window the form is done with: cancelled, or with the container it made.
pub struct Done(pub Option<Key>);

struct PortRow {
    host: Entity<InputState>,
    container: Entity<InputState>,
    udp: bool,
    /// Filled in from the image, so the container's side needs no box.
    from_image: bool,
    /// About the port on this PC: why it isn't the usual one, or who has it.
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

/// What Docker Hub answered, and to what.
#[derive(Clone, Default, PartialEq)]
enum Online {
    #[default]
    Nothing,
    Searching,
    Repositories(Vec<HubRepository>),
    Versions(Vec<String>),
    Failed,
}

/// A line in the list under the Image box.
#[derive(Clone)]
struct Suggestion {
    /// What goes in the box. One ending in a colon goes on to the versions.
    value: String,
    note: String,
}

const RESTART: [(&str, &str); 4] = [("no", "Never"), ("on-failure", "On failure"), ("unless-stopped", "Unless stopped"), ("always", "Always")];

pub struct RunView {
    state: Entity<AppState>,
    /// The engine to run on, by its ID.
    engine: String,
    image: Entity<InputState>,
    name: Entity<InputState>,
    command: Entity<InputState>,
    ports: Vec<PortRow>,
    /// Open the image's own ports once it's downloaded, as they aren't known before that.
    open_later: bool,
    env: Vec<EnvRow>,
    volumes: Vec<VolumeRow>,
    network: String,
    restart: &'static str,
    start: bool,
    auto_remove: bool,
    more: bool,
    running: bool,
    error: Option<String>,
    /// The image whose ports were last filled in.
    inspected: Option<String>,
    /// The list under the Image box is open, with this line picked out.
    suggesting: bool,
    picked: Option<usize>,
    online: Online,
    _online: Option<Task<()>>,
    _inspect: Option<Task<()>>,
    _check: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Done> for RunView {}

impl RunView {
    pub fn new(state: Entity<AppState>, prefill: RunPrefill, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let image = cx.new(|cx| InputState::new(window, cx).placeholder("Search, or type a full name").default_value(prefill.image.clone().unwrap_or_default()));
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Picked for you").default_value(prefill.name.clone().unwrap_or_default()));
        let command = cx.new(|cx| InputState::new(window, cx).placeholder("The image's own"));
        let subs = vec![
            cx.observe(&state, |this, _, cx| this.on_state(cx)),
            cx.subscribe_in(&image, window, |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => this.on_typed(cx),
                InputEvent::Blur => this.close_suggestions(window, cx),
                InputEvent::PressEnter { .. } => match this.picked.and_then(|ix| this.suggestions(cx).into_iter().nth(ix)) {
                    Some(s) if this.suggesting => this.pick(s, window, cx),
                    _ => this.close_suggestions(window, cx),
                },
                _ => {}
            }),
        ];
        let engine = {
            let s = state.read(cx);
            let usable = s.usable_engines();
            let usual = s.settings.engine_for_new().map(|e| e.id.clone());
            [prefill.engine.clone(), usual].into_iter().flatten().find(|id| usable.iter().any(|e| e.id == *id)).or_else(|| usable.first().map(|e| e.id.clone())).unwrap_or_default()
        };
        let mut this = Self {
            state,
            engine,
            image,
            name,
            command,
            ports: vec![],
            open_later: true,
            env: vec![],
            volumes: vec![],
            network: String::new(),
            restart: "no",
            start: true,
            auto_remove: false,
            more: prefill.name.is_some(),
            running: false,
            error: None,
            inspected: None,
            suggesting: false,
            picked: None,
            online: Online::Nothing,
            _online: None,
            _inspect: None,
            _check: None,
            _subs: subs,
        };
        this.add_env(window, cx);
        this.add_volume(window, cx);
        if prefill.image.is_some() {
            this.inspect_image(window, cx);
        }
        this
    }

    /// Puts the cursor in the Image box when that is what comes next.
    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.typed(cx).is_empty() {
            self.image.update(cx, |i, cx| i.focus(window, cx));
        }
    }

    pub fn is_running(&self) -> bool {
        self.running
    }

    fn on_state(&mut self, cx: &mut Context<Self>) {
        // The engine may have been turned off while the form was open.
        let usable = self.state.read(cx).usable_engines();
        if !usable.iter().any(|e| e.id == self.engine) {
            self.engine = usable.first().map(|e| e.id.clone()).unwrap_or_default();
            self.network.clear();
        }
        cx.notify();
    }

    fn typed(&self, cx: &App) -> String {
        self.image.read(cx).value().trim().to_string()
    }

    // ---- Suggestions ----

    fn on_typed(&mut self, cx: &mut Context<Self>) {
        self.suggesting = true;
        self.picked = None;
        self.error = None;
        self.look_online(cx);
        cx.notify();
    }

    /// Asks Docker Hub about what was typed, once the typing pauses.
    fn look_online(&mut self, cx: &mut Context<Self>) {
        self._online = None;
        self.online = Online::Nothing;
        let query = Query::parse(&self.typed(cx));
        if !self.state.read(cx).settings.suggest_images || query.is_other_registry() || (query.version.is_none() && query.repository.len() < 2) {
            return;
        }
        self.online = Online::Searching;
        self._online = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            let found = containerui_core::run(async move {
                Ok(match &query.version {
                    Some(v) => Online::Versions(suggest::hub_versions(&query.repository, v, 8).await?),
                    None => Online::Repositories(suggest::search_hub(&query.repository, 4).await?),
                })
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                this.online = found.unwrap_or(Online::Failed);
                // After picking a repository, the first version is the likely next choice.
                if this.suggesting && this.picked.is_none() && this.image.read(cx).value().ends_with(':') && !this.suggestions(cx).is_empty() {
                    this.picked = Some(0);
                }
                cx.notify();
            });
        }));
    }

    fn local_suggestions(&self, cx: &App) -> Vec<Suggestion> {
        let s = self.state.read(cx);
        let typed = self.typed(cx);
        let several = s.usable_engines().len() > 1;
        suggest::local(&s.images, &typed, if typed.is_empty() { 6 } else { 4 })
            .into_iter()
            .map(|l| {
                let engines: Vec<String> = l.engines.iter().map(|e| s.engine_name(e)).collect();
                Suggestion { value: l.reference, note: if several { engines.join(", ") } else { String::new() } }
            })
            .collect()
    }

    fn online_suggestions(&self, local: &[Suggestion], cx: &App) -> Vec<Suggestion> {
        match &self.online {
            Online::Repositories(found) => found.iter().map(|r| Suggestion { value: format!("{}:", r.name), note: if r.official { "Official".into() } else { String::new() } }).collect(),
            Online::Versions(found) => {
                let repository = Query::parse(&self.typed(cx)).repository;
                found.iter().map(|v| Suggestion { value: format!("{repository}:{v}"), note: String::new() }).filter(|s| !local.iter().any(|l| l.value == s.value)).take(5).collect()
            }
            _ => vec![],
        }
    }

    fn suggestions(&self, cx: &App) -> Vec<Suggestion> {
        let mut all = self.local_suggestions(cx);
        let online = self.online_suggestions(&all, cx);
        all.extend(online);
        all
    }

    fn pick(&mut self, s: Suggestion, window: &mut Window, cx: &mut Context<Self>) {
        let goes_on = s.value.ends_with(':');
        // Replacing leaves the cursor at the end, and setting the value doesn't count as typing.
        self.image.update(cx, |i, cx| i.set_value(s.value, window, cx));
        self.picked = None;
        if goes_on {
            self.image.update(cx, |i, cx| i.focus(window, cx));
            self.suggesting = true;
            self.look_online(cx);
        } else {
            self.close_suggestions(window, cx);
        }
        cx.notify();
    }

    fn close_suggestions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.suggesting = false;
        self.picked = None;
        self._online = None;
        let typed = self.image.read(cx).value().to_string();
        let name = typed.trim().trim_end_matches(':').to_string();
        if name != typed {
            self.image.update(cx, |i, cx| i.set_value(name, window, cx));
        }
        self.inspect_image(window, cx);
        cx.notify();
    }

    /// The keys that work in the list while the cursor is in the box.
    fn on_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.suggesting {
            // Down opens it again.
            if key == "down" && self.image.read(cx).focus_handle(cx).is_focused(window) {
                self.on_typed(cx);
                return true;
            }
            return false;
        }
        let count = self.suggestions(cx).len();
        match key {
            "down" if count > 0 => self.picked = Some(self.picked.map_or(0, |ix| (ix + 1) % count)),
            "up" if count > 0 => self.picked = Some(self.picked.map_or(count - 1, |ix| (ix + count - 1) % count)),
            "escape" => self.close_suggestions(window, cx),
            _ => return false,
        }
        cx.notify();
        true
    }

    // ---- Ports ----

    fn input(&mut self, placeholder: &'static str, value: String, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let i = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(value));
        self._subs.push(cx.subscribe(&i, |_, _, ev: &InputEvent, cx| {
            if let InputEvent::Change = ev {
                cx.notify()
            }
        }));
        i
    }

    #[allow(clippy::too_many_arguments)]
    fn add_port(&mut self, host: String, container: String, udp: bool, from_image: bool, note: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.input("Any", host, window, cx);
        self._subs.push(cx.subscribe(&host, |this, _, ev: &InputEvent, cx| {
            if let InputEvent::Change = ev {
                this.check_ports(cx);
            }
        }));
        let container = self.input("Such as 80", container, window, cx);
        self.ports.push(PortRow { host, container, udp, from_image, note });
        cx.notify();
    }

    /// Says so when a port that was typed is taken, by a container or by another program.
    fn check_ports(&mut self, cx: &mut Context<Self>) {
        let wanted: Vec<(EntityId, Option<u16>)> = self.ports.iter().map(|p| (p.host.entity_id(), p.host.read(cx).value().trim().parse().ok())).collect();
        let taken = taken_ports(self.state.read(cx));
        self._check = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(300)).await;
            let found = containerui_core::spawn(async move {
                let mut out = HashMap::new();
                for (id, port) in wanted {
                    if let Some(port) = port
                        && let Some(holder) = ports::holder(port, &taken).await
                    {
                        out.insert(id, taken_note(port, &holder) + ".");
                    }
                }
                out
            })
            .await
            .unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                for p in &mut this.ports {
                    p.note = found.get(&p.host.entity_id()).cloned();
                }
                cx.notify();
            });
        }));
    }

    /// Fills in the image's ports when an engine has it. The ports the user added stay.
    fn inspect_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.typed(cx);
        if self.inspected.as_deref() == Some(typed.as_str()) {
            return;
        }
        self.inspected = Some(typed.clone());
        self._inspect = None;
        self.open_later = true;
        self.ports.retain(|p| !p.from_image);
        let s = self.state.read(cx);
        let has = suggest::engines_with(&s.images, &typed);
        // Any engine's copy will do: the ports are the same.
        let Some(engine) = has.iter().find(|e| **e == self.engine).or(has.first()) else { return };
        let Some(docker) = s.hub.docker(engine) else { return };
        let reference = s.images.iter().find(|i| i.engine == *engine && containerui_core::util::short_image(&i.reference()).eq_ignore_ascii_case(&Query::parse(&typed).reference()));
        let Some(reference) = reference.map(|i| i.id.clone()) else { return };
        let taken = taken_ports(s);
        self._inspect = Some(cx.spawn_in(window, async move |this, cx| {
            let found = containerui_core::run(async move {
                let details = api::inspect_image(&docker, &reference).await?;
                Ok(pick_ports(&details.exposed_ports, taken).await)
            })
            .await;
            let Ok(found) = found else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                this.open_later = false;
                for (b, note) in found {
                    this.add_port(b.host, b.container, b.udp, true, note, window, cx);
                }
                cx.notify();
            });
        }));
    }

    // ---- The rest of the form ----

    fn add_env(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.input("NAME", String::new(), window, cx);
        let value = self.input("value", String::new(), window, cx);
        // Hide the value as it's typed when the name looks like a password.
        let v = value.clone();
        self._subs.push(cx.subscribe_in(&key, window, move |_, key, ev: &InputEvent, window, cx| {
            if let InputEvent::Change = ev {
                let secret = is_secret_name(&key.read(cx).value());
                v.update(cx, |v, cx| v.set_masked(secret, window, cx));
            }
        }));
        self.env.push(EnvRow { key, value });
        cx.notify();
    }

    fn add_volume(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let source = self.input("Volume or folder", String::new(), window, cx);
        let target = self.input("Folder in the container", String::new(), window, cx);
        self.volumes.push(VolumeRow { source, target, read_only: false });
        cx.notify();
    }

    fn request(&self, cx: &App) -> Result<RunRequest, String> {
        let read = |i: &Entity<InputState>| i.read(cx).value().trim().to_string();
        let image = self.typed(cx).trim_end_matches(':').to_string();
        if image.is_empty() {
            return Err("Choose an image to run.".into());
        }
        let mut ports = vec![];
        for p in &self.ports {
            let (host, container) = (read(&p.host), read(&p.container));
            if host.is_empty() && container.is_empty() {
                continue;
            }
            if let Some(bad) = [(&container, false), (&host, true)].into_iter().find(|(v, optional)| !(*optional && v.is_empty()) && v.parse::<u16>().is_err()) {
                return Err(if bad.0.is_empty() { "Say which port in the container to open.".into() } else { format!("“{}” isn't a port number.", bad.0) });
            }
            ports.push(PortBinding { host, container, udp: p.udp });
        }
        let env = self.env.iter().map(|e| (read(&e.key), e.value.read(cx).value().to_string())).filter(|(k, _)| !k.is_empty()).collect();
        let mut volumes = vec![];
        for v in &self.volumes {
            let (source, target) = (read(&v.source), read(&v.target));
            if source.is_empty() && target.is_empty() {
                continue;
            }
            if source.is_empty() || !target.starts_with('/') {
                return Err("Storage needs a volume or folder, and a folder in the container that starts with “/”.".into());
            }
            volumes.push(VolumeBinding { source, target, read_only: v.read_only });
        }
        let command = read(&self.command);
        if !command.is_empty() && split_command(&command).is_empty() {
            return Err("The command couldn't be read.".into());
        }
        Ok(RunRequest {
            image,
            name: read(&self.name),
            ports,
            volumes,
            env,
            network: self.network.clone(),
            restart: self.restart.to_string(),
            command,
            auto_remove: self.auto_remove,
            start: self.start,
        })
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        let request = self.request(cx);
        let s = self.state.read(cx);
        let (mut req, engine) = match (request, s.settings.engine(&self.engine).cloned()) {
            (Ok(r), Some(e)) => (r, e),
            (Err(e), _) => {
                self.error = Some(e);
                cx.notify();
                return;
            }
            (_, None) => {
                self.error = Some("Turn on an engine first.".into());
                cx.notify();
                return;
            }
        };
        let (hub, was_running, taken) = (s.hub.clone(), s.is_running(&engine.id), taken_ports(s));
        // Its ports are only known once it's there, and then they are opened on free ones.
        let open_later = self.open_later && req.ports.is_empty();
        self.running = true;
        self.error = None;
        cx.notify();
        let (image, start, id, engine_name) = (req.image.clone(), req.start, engine.id.clone(), engine.name.clone());
        let title = if start { format!("Running {image}") } else { format!("Creating a container from {image}") };
        let (job, progress) = self.state.update(cx, |s, cx| s.start_job(title, cx));
        let state = self.state.clone();
        // Detached, so leaving the form doesn't stop it halfway.
        cx.spawn(async move |this, cx| {
            let r = containerui_core::run(async move {
                if !was_running {
                    progress.set(format!("Starting {engine_name}"), None);
                }
                let docker = hub.ensure_running(&engine.id).await?;
                let pulling = |p: &api::PullProgress| progress.set(format!("Downloading: {}", p.summary()), p.fraction());
                if open_later {
                    let details = match api::inspect_image(&docker, &req.image).await {
                        Ok(d) => d,
                        Err(_) => {
                            api::pull_image(&docker, &req.image, pulling).await?;
                            api::inspect_image(&docker, &req.image).await?
                        }
                    };
                    req.ports = pick_ports(&details.exposed_ports, taken).await.into_iter().map(|(b, _)| b).collect();
                }
                api::run_container(&docker, &req, |p| engine.host_path_for_engine(p), pulling).await
            })
            .await;
            state.update(cx, |s, cx| {
                s.finish_job(job, cx);
                match &r {
                    Ok(_) => s.notify(Tone::Success, if start { format!("{image} is running.") } else { format!("Made a container from {image}.") }, cx),
                    Err(e) => s.notify(Tone::Error, format!("Couldn't run {image}: {e}"), cx),
                }
                s.refresh(&id, Lists::ALL, cx);
            });
            let _ = this.update(cx, |this, cx| {
                this.running = false;
                match r {
                    Ok(container) => cx.emit(Done(Some(Key::new(id, container)))),
                    Err(e) => this.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---- Rendering ----

    fn render_image(&self, cx: &mut Context<Self>) -> Div {
        div()
            .relative()
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if this.on_key(ev.keystroke.key.as_str(), window, cx) {
                    cx.stop_propagation();
                }
            }))
            // A click in the box opens the list, as there may be something in it worth picking.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if !this.suggesting {
                        this.on_typed(cx);
                    }
                }),
            )
            .child(Input::new(&self.image).aria_label("Image"))
            .when(self.suggesting, |d| d.children(self.render_suggestions(cx)))
    }

    fn render_suggestions(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let typed = self.typed(cx);
        let query = Query::parse(&typed);
        let local = self.local_suggestions(cx);
        let online = self.online_suggestions(&local, cx);
        let by_hub = self.state.read(cx).settings.suggest_images;
        let note = if !typed.is_empty() && query.is_other_registry() {
            (local.is_empty() || by_hub).then_some("Only Docker Hub is searched. This name is used as you typed it.")
        } else {
            match &self.online {
                Online::Failed => Some("Docker Hub couldn't be reached. This name is used as you typed it."),
                Online::Searching if online.is_empty() => Some("Searching Docker Hub…"),
                _ if local.is_empty() && online.is_empty() && !typed.is_empty() => Some("No matches. This name is used as you typed it."),
                _ => None,
            }
        };
        if local.is_empty() && online.is_empty() && note.is_none() {
            return None;
        }
        let marks = words(&typed);
        let heading = |text: &'static str, right: &'static str| {
            h_flex().px(px(10.)).pt(px(8.)).pb(px(4.)).text_size(px(13.)).text_color(Palette::muted()).child(div().flex_1().child(text)).child(right)
        };
        let first_online = local.len();
        let row = |ix: usize, s: Suggestion| {
            let shown = s.value.trim_end_matches(':').to_string();
            h_flex()
                .id(("suggestion", ix))
                .role(Role::ListBoxOption)
                .aria_label(s.value.clone())
                .aria_selected(self.picked == Some(ix))
                .h(px(36.))
                .px(px(10.))
                .gap(px(12.))
                .rounded(px(4.))
                .cursor_pointer()
                .when(self.picked == Some(ix), |d| d.bg(Palette::selected()))
                .hover(|d| d.bg(Palette::hover()))
                .child(div().flex_1().min_w_0().truncate().child(marked(shown, &marks)))
                .child(ui::muted(s.note.clone()).text_size(px(13.)))
                // Mouse down, so the pick lands before the box loses the cursor and the list goes.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, w, cx| {
                        cx.stop_propagation();
                        w.prevent_default();
                        this.pick(s.clone(), w, cx);
                    }),
                )
                .into_any_element()
        };
        let locals: Vec<_> = local.into_iter().enumerate().map(|(ix, s)| row(ix, s)).collect();
        let onlines: Vec<_> = online.into_iter().enumerate().map(|(ix, s)| row(first_online + ix, s)).collect();
        let hub = if query.version.is_some() { "Versions on Docker Hub" } else { "Docker Hub" };
        Some(deferred(
            v_flex()
                .occlude()
                .absolute()
                .top(px(40.))
                .left_0()
                .w_full()
                .p(px(4.))
                .bg(Palette::panel())
                .border_1()
                .border_color(Palette::border())
                .rounded(px(6.))
                .shadow_lg()
                .when(!locals.is_empty(), |d| d.child(heading("On this PC", "")).children(locals))
                .when(!onlines.is_empty(), |d| d.child(heading(hub, "Downloads when you run it")).children(onlines))
                .when_some(note, |d, text| d.child(div().px(px(10.)).py(px(9.)).child(ui::hint(text)))),
        ))
    }

    fn render_engines(&self, cx: &mut Context<Self>) -> Option<Div> {
        let s = self.state.read(cx);
        let engines = s.usable_engines();
        let engine = engines.iter().find(|e| e.id == self.engine)?;
        let typed = self.typed(cx);
        let note = if s.engine(&engine.id).status == containerui_core::hub::EngineStatus::Starting {
            format!("{} is starting.", engine.name)
        } else if !s.is_running(&engine.id) {
            format!("Starts {} first. The image is downloaded if it isn't there.", engine.name)
        } else if typed.is_empty() || self.suggesting {
            String::new()
        } else if suggest::engines_with(&s.images, &typed).contains(&engine.id) {
            "The image is already there.".into()
        } else {
            "Downloads the image first.".into()
        };
        let several = engines.len() > 1;
        if !several && note.is_empty() {
            return None;
        }
        let view = cx.entity().downgrade();
        let options: Vec<(String, SharedString)> = engines.iter().map(|e| (e.id.clone(), e.name.clone().into())).collect();
        Some(
            labeled("Run on")
                .child(if several {
                    ui::choice("run-on", options, &self.engine, true, move |id, _, cx| {
                        let _ = view.update(cx, |this, cx| {
                            if this.engine != id {
                                this.engine = id;
                                // Networks are each engine's own.
                                this.network.clear();
                                cx.notify();
                            }
                        });
                    })
                } else {
                    div().child(engine.name.clone())
                })
                .when(!note.is_empty(), |d| d.child(ui::hint(note))),
        )
    }

    fn render_ports(&self, cx: &mut Context<Self>) -> Div {
        let several = self.ports.len() > 1;
        let has_image = !self.typed(cx).is_empty();
        let later = self.open_later && self.ports.is_empty() && has_image && self._inspect.is_none();
        let note = if later {
            "Picked for you once the image is downloaded."
        } else if self.ports.is_empty() && has_image {
            "None. Nothing on this PC can reach it."
        } else {
            ""
        };
        labeled("Port on this PC")
            .children(self.ports.iter().enumerate().map(|(i, p)| {
                let known = p.from_image;
                let inside = p.container.read(cx).value().to_string();
                v_flex()
                    .gap(px(6.))
                    .child(
                        h_flex()
                            .gap(px(10.))
                            .child(div().w(px(120.)).child(Input::new(&p.host).aria_label("Port on this PC")))
                            .when(known && several, |d| d.child(ui::muted(format!("for {inside}{} in the container", if p.udp { " (UDP)" } else { "" }))))
                            .when(!known, |d| {
                                d.child(ui::muted("for"))
                                    .child(div().w(px(120.)).child(Input::new(&p.container).aria_label("Port in the container")))
                                    .child(ui::muted("in the container"))
                                    .child(Checkbox::new(("udp", i)).label("UDP").checked(p.udp).on_click(cx.listener(move |this, v: &bool, _, cx| {
                                        this.ports[i].udp = *v;
                                        cx.notify();
                                    })))
                            })
                            .child(ui::icon_button(("rm-port", i), IconName::X, "Don't open this port").on_click(cx.listener(move |this, _, _, cx| {
                                this.ports.remove(i);
                                cx.notify();
                            }))),
                    )
                    .children(p.note.clone().map(ui::hint))
            }))
            .when(!note.is_empty(), |d| {
                d.child(
                    h_flex().gap(px(6.)).child(ui::hint(note)).when(later, |d| {
                        d.child(ui::icon_button("rm-later", IconName::X, "Don't open any").xsmall().on_click(cx.listener(|this, _, _, cx| {
                            this.open_later = false;
                            cx.notify();
                        })))
                    }),
                )
            })
            .child(h_flex().child(ui::link("add-port", "Add a port").text_size(px(13.)).on_click(cx.listener(|this, _, w, cx| {
                this.add_port(String::new(), String::new(), false, false, None, w, cx);
            }))))
    }

    fn render_storage(&self, cx: &mut Context<Self>) -> Div {
        let volumes: Vec<String> = self.state.read(cx).volumes.iter().filter(|v| v.engine == self.engine && !v.is_anonymous()).map(|v| v.name.clone()).collect();
        labeled("Storage")
            .children(self.volumes.iter().enumerate().map(|(i, v)| {
                let (names, view) = (volumes.clone(), cx.entity().downgrade());
                let used = !v.source.read(cx).value().is_empty();
                v_flex()
                    .gap(px(6.))
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .child(div().flex_1().min_w_0().child(Input::new(&v.source).aria_label("Volume or folder")))
                            .child(
                                Button::new(("pick-source", i)).ghost().small().icon(ui::icon(IconName::ChevronDown)).tooltip("Choose").accessibility_label("Choose a volume or folder").dropdown_menu(
                                    move |mut menu, _, _| {
                                        let v0 = view.clone();
                                        menu = menu.item(PopupMenuItem::new("A folder on this PC…").icon(ui::icon(IconName::FolderOpen)).on_click(move |_, w, cx| {
                                            let v0 = v0.clone();
                                            let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Choose".into()) });
                                            w.spawn(cx, async move |cx| {
                                                let Ok(Ok(Some(paths))) = rx.await else { return };
                                                let Some(path) = paths.first().map(|p| p.display().to_string()) else { return };
                                                let _ = v0.update_in(cx, |this, w, cx| this.set_source(i, path, w, cx));
                                            })
                                            .detach();
                                        }));
                                        if !names.is_empty() {
                                            menu = menu.separator();
                                        }
                                        for n in &names {
                                            let (v1, n2) = (view.clone(), n.clone());
                                            menu = menu.item(PopupMenuItem::new(n.clone()).icon(ui::icon(IconName::Database)).on_click(move |_, w, cx| {
                                                let _ = v1.update(cx, |this, cx| this.set_source(i, n2.clone(), w, cx));
                                            }));
                                        }
                                        menu
                                    },
                                ),
                            )
                            .child(ui::muted("at"))
                            .child(div().flex_1().min_w_0().child(Input::new(&v.target).aria_label("Folder in the container"))),
                    )
                    .when(used, |d| {
                        d.child(Checkbox::new(("read-only", i)).label("Read-only").checked(v.read_only).on_click(cx.listener(move |this, on: &bool, _, cx| {
                            this.volumes[i].read_only = *on;
                            cx.notify();
                        })))
                    })
            }))
            .when(self.volumes.last().is_some_and(|v| !v.source.read(cx).value().is_empty()), |d| {
                d.child(h_flex().child(ui::link("add-volume", "Add another").text_size(px(13.)).on_click(cx.listener(|this, _, w, cx| this.add_volume(w, cx)))))
            })
    }

    fn set_source(&mut self, row: usize, source: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(v) = self.volumes.get(row) {
            v.source.update(cx, |s, cx| s.set_value(source, window, cx));
            cx.notify();
        }
    }

    fn render_variables(&self, cx: &mut Context<Self>) -> Div {
        labeled("Variables")
            .children(self.env.iter().map(|e| {
                let secret = is_secret_name(&e.key.read(cx).value());
                h_flex()
                    .gap(px(8.))
                    .child(div().w(px(200.)).flex_none().child(Input::new(&e.key).aria_label("Name")))
                    .child(ui::muted("="))
                    .child(div().flex_1().min_w_0().child(Input::new(&e.value).aria_label("Value").when(secret, |i| i.mask_toggle())))
            }))
            .when(self.env.last().is_some_and(|e| !e.key.read(cx).value().is_empty()), |d| {
                d.child(h_flex().child(ui::link("add-variable", "Add another").text_size(px(13.)).on_click(cx.listener(|this, _, w, cx| this.add_env(w, cx)))))
            })
    }

    fn render_more(&self, cx: &mut Context<Self>) -> Div {
        let networks: Vec<String> = self.state.read(cx).networks.iter().filter(|n| n.engine == self.engine).map(|n| n.name.clone()).collect();
        let (view, view2) = (cx.entity().downgrade(), cx.entity().downgrade());
        let usual = "The usual one";
        let current = if self.network.is_empty() { usual.to_string() } else { self.network.clone() };
        v_flex()
            .gap(px(22.))
            .child(labeled("Name").child(Input::new(&self.name).aria_label("Name")))
            .child(self.render_storage(cx))
            .child(self.render_variables(cx))
            .child(labeled("Command").child(Input::new(&self.command).aria_label("Command")))
            .child(
                labeled("Network").child(h_flex().child(Button::new("network").outline().label(current).dropdown_caret(true).dropdown_menu(move |mut menu, _, _| {
                    for n in std::iter::once(None).chain(networks.iter().map(Some)) {
                        let (view, name) = (view.clone(), n.cloned().unwrap_or_default());
                        menu = menu.item(PopupMenuItem::new(n.cloned().unwrap_or_else(|| usual.into())).on_click(move |_, _, cx| {
                            let _ = view.update(cx, |this, cx| {
                                this.network = name.clone();
                                cx.notify();
                            });
                        }));
                    }
                    menu
                }))),
            )
            .child(labeled("Restart it").child(ui::choice("restart", RESTART.map(|(v, l)| (v, l.into())), &self.restart, true, move |v, _, cx| {
                let _ = view2.update(cx, |this, cx| {
                    this.restart = v;
                    cx.notify();
                });
            })))
            .child(
                v_flex()
                    .gap(px(12.))
                    .child(Checkbox::new("start").label("Start it now").checked(self.start).on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.start = *v;
                        cx.notify();
                    })))
                    .child(Checkbox::new("rm").label("Delete it when it stops").checked(self.auto_remove).on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.auto_remove = *v;
                        cx.notify();
                    }))),
            )
            .child(h_flex().child(ui::link("copy-command", "Copy as a command").text_size(px(13.)).on_click(cx.listener(|this, _, _, cx| {
                let cli = this.state.read(cx).settings.engine(&this.engine).map(|e| e.kind.cli()).unwrap_or("docker");
                match this.request(cx) {
                    Ok(r) => cx.write_to_clipboard(ClipboardItem::new_string(r.preview(cli))),
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            }))))
    }
}

/// A part of the form, under its name.
fn labeled(label: &'static str) -> Div {
    v_flex().gap(px(8.)).child(ui::hint(label))
}

/// Ports containers on any engine open on this PC, with who has each. Stopped containers count too:
/// they would clash when started again.
fn taken_ports(s: &AppState) -> HashMap<u16, String> {
    let mut containers: Vec<_> = s.containers.iter().collect();
    // Running containers last, so they win when two have the same port.
    containers.sort_by_key(|c| c.is_running());
    containers.iter().flat_map(|c| c.ports.iter().filter_map(|p| p.public).map(|p| (p, c.name.clone()))).collect()
}

fn taken_note(port: u16, by: &Holder) -> String {
    match by {
        Holder::Container(name) => format!("{port} is taken by {name}"),
        Holder::Other => format!("{port} is used by another program"),
    }
}

/// A port on this PC for each the image opens, such as "80/tcp": the same one, or the next that's free.
async fn pick_ports(exposed: &[String], mut taken: HashMap<u16, String>) -> Vec<(PortBinding, Option<String>)> {
    let mut seen = HashSet::new();
    let mut out = vec![];
    for spec in exposed {
        let (port, protocol) = spec.split_once('/').unwrap_or((spec.as_str(), "tcp"));
        let Ok(inside) = port.parse::<u16>() else { continue };
        if !seen.insert((inside, protocol.to_string())) {
            continue;
        }
        let got = ports::pick(inside, &taken).await;
        taken.insert(got.port, "another port here".into());
        let note = got.taken_by.map(|by| taken_note(got.wanted, &by) + if got.port == got.wanted { "." } else { ", so this uses the next free one." });
        out.push((PortBinding { host: got.port.to_string(), container: inside.to_string(), udp: protocol == "udp" }, note));
    }
    out
}

impl Render for RunView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let can_run = !self.typed(cx).is_empty() && !self.running && !self.engine.is_empty();
        let more = self.more;
        div().id("run-page").size_full().overflow_y_scroll().bg(Palette::editor()).child(
            v_flex()
                .mx_auto()
                .w_full()
                .max_w(px(584.))
                .px(px(32.))
                .py(px(44.))
                .gap(px(22.))
                .child(ui::title("Run a container"))
                .child(labeled("Image").child(self.render_image(cx)))
                .children(self.render_engines(cx))
                .child(self.render_ports(cx))
                .child(
                    ui::disclosure("more-options", "More options", more)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.more = !this.more;
                            cx.notify();
                        })),
                )
                .when(more, |d| d.child(self.render_more(cx)))
                .when_some(self.error.clone(), |d, e| d.child(div().text_color(Palette::red_text()).child(e)))
                .child(
                    h_flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(Button::new("cancel").ghost().label(if self.running { "Close" } else { "Cancel" }).on_click(cx.listener(|_, _, _, cx| cx.emit(Done(None)))))
                        .child(
                            Button::new("run-submit")
                                .primary()
                                .label(if self.start { "Run" } else { "Create" })
                                .loading(self.running)
                                .disabled(!can_run)
                                .on_click(cx.listener(|this, _, _, cx| this.run(cx))),
                        ),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::pick_ports;

    #[test]
    fn a_taken_port_moves_on_and_says_why() {
        let taken = HashMap::from([(47_311, "shop-db".to_string())]);
        let exposed = ["47311/tcp", "47311/tcp", "47312/udp", "nonsense"].map(String::from);
        let got = futures::executor::block_on(containerui_core::run(async move { Ok(pick_ports(&exposed, taken).await) })).unwrap();
        assert_eq!(got.len(), 2);
        let host: u16 = got[0].0.host.parse().unwrap();
        assert!(host > 47_311);
        assert_eq!(got[0].1.as_deref(), Some("47311 is taken by shop-db, so this uses the next free one."));
        // The second can't have what the first was just given.
        assert_ne!(got[0].0.host, got[1].0.host);
        assert!(got[1].0.udp);
    }
}
