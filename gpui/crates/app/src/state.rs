//! Everything the screens show about the engines, kept up to date from their live events.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::time::Duration;

use containerui_core::hub::{EngineStatus, Hub, HubEvent};
use containerui_core::model::*;
use containerui_core::model::Image;
use containerui_core::engine::EngineConfig;
use containerui_core::settings::{ListLayout, Settings};
use containerui_core::update::UpdateCheck;
use containerui_core::{Docker, api};
use futures::StreamExt;
use gpui_kit::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lists {
    pub containers: bool,
    pub images: bool,
    pub volumes: bool,
    pub networks: bool,
}

impl Lists {
    pub const ALL: Lists = Lists { containers: true, images: true, volumes: true, networks: true };
    fn any(self) -> bool {
        self.containers || self.images || self.volumes || self.networks
    }
    fn merge(&mut self, o: Lists) {
        self.containers |= o.containers;
        self.images |= o.images;
        self.volumes |= o.volumes;
        self.networks |= o.networks;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Success,
    Warning,
    Error,
}

#[derive(Clone, Debug)]
pub struct Activity {
    pub tone: Tone,
    pub message: String,
    pub at: chrono::DateTime<chrono::Local>,
}

/// Something long-running the app is doing, such as pulling an image or starting the engine.
#[derive(Clone, Debug)]
pub struct Job {
    pub id: u64,
    pub title: String,
    /// Where it is, such as "Downloading 120 MB of 400 MB".
    pub detail: String,
    /// From 0 to 1, when it can be told.
    pub progress: Option<f32>,
}

/// Reports how a job is going. It can be moved to the engine's runtime and used from there.
#[derive(Clone)]
pub struct JobProgress(futures::channel::mpsc::UnboundedSender<(String, Option<f32>)>);

impl JobProgress {
    pub fn set(&self, detail: impl Into<String>, progress: Option<f32>) {
        let _ = self.0.unbounded_send((detail.into(), progress));
    }
}

/// Asks the window to show a notification.
#[derive(Clone, Debug)]
pub struct Notice {
    pub tone: Tone,
    pub message: String,
    /// Also show it as an OS notification.
    pub system: bool,
}

/// How one engine is doing.
#[derive(Clone, Debug)]
pub struct EngineState {
    pub status: EngineStatus,
    pub info: Option<EngineInfo>,
    /// Its lists have been read since it came up.
    pub loaded: bool,
    pub load_error: Option<String>,
    /// Another engine that turned out to be the same Docker, such as Docker Desktop and the socket it
    /// puts in a WSL distro. Everything is listed under that one only.
    pub same_as: Option<String>,
}

impl Default for EngineState {
    fn default() -> Self {
        Self { status: EngineStatus::Connecting, info: None, loaded: false, load_error: None, same_as: None }
    }
}

/// What is known about an engine's updates.
#[derive(Clone, Debug, PartialEq)]
pub enum UpdateState {
    Checking,
    Checked(UpdateCheck),
    Failed(String),
    Updating,
}

struct EngineUpdate {
    state: UpdateState,
    /// When the last check finished.
    checked: Option<chrono::DateTime<chrono::Local>>,
}

/// How often a running engine is checked for a newer version.
const UPDATE_EVERY: chrono::TimeDelta = chrono::TimeDelta::hours(12);

pub struct AppState {
    pub hub: Hub,
    pub settings: Settings,
    engines: HashMap<String, EngineState>,
    updates: HashMap<String, EngineUpdate>,
    /// Those of every running engine, sorted by name.
    pub containers: Vec<Container>,
    pub images: Vec<Image>,
    pub volumes: Vec<Volume>,
    pub networks: Vec<Network>,
    /// The window is open and not minimized or on another desktop. It needn't have the focus.
    window_visible: bool,
    /// The screen is locked or off.
    away: bool,
    /// Asks for container usage now rather than at the next poll.
    poll_usage: futures::channel::mpsc::UnboundedSender<()>,
    /// The container whose usage is on screen; only its usage is read.
    watched: Option<Key>,
    pub usage: Option<Usage>,
    /// Things with an operation in flight.
    busy: HashSet<Key>,
    pub activity: Vec<Activity>,
    /// Work that is going on, newest first.
    pub jobs: Vec<Job>,
    /// Whether the tray icon is showing, so closing the window can leave ContainerUI running in it.
    pub tray: bool,
    next_job: u64,
    /// Containers the user stopped, so their exit isn't reported as unexpected.
    expected_exits: HashSet<Key>,
    /// Lists to read again, by engine, and the engines being read now.
    pending: HashMap<String, Lists>,
    reading: HashSet<String>,
    _tasks: Vec<Task<()>>,
}

impl EventEmitter<Notice> for AppState {}

impl AppState {
    pub fn new(settings: Settings, cx: &mut Context<Self>) -> Self {
        let (hub, mut rx) = Hub::new(&settings);
        let events = cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.next().await {
                if this.update(cx, |this, cx| this.on_hub(ev, cx)).is_err() {
                    break;
                }
            }
        });
        let (poll_usage, mut poll) = futures::channel::mpsc::unbounded::<()>();
        let usage = cx.spawn(async move |this, cx| {
            loop {
                let Ok(work) = this.update(cx, |this, _| this.usage_to_read()) else { break };
                if let Some((docker, key)) = work {
                    let id = key.id.clone();
                    let read = containerui_core::spawn(async move { api::usage(&docker, &id).await.ok() }).await.ok().flatten();
                    let _ = this.update(cx, |this, cx| {
                        if this.watched.as_ref() == Some(&key) {
                            this.usage = read;
                            cx.notify();
                        }
                    });
                    futures::future::select(cx.background_executor().timer(Duration::from_secs(5)), poll.next()).await;
                } else if poll.next().await.is_none() {
                    // Nothing to read until someone asks.
                    break;
                }
            }
        });
        // Looks again now and then; the check itself skips engines checked recently.
        let updates = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(30 * 60)).await;
                if this.update(cx, |this, cx| this.check_updates_if_due(cx)).is_err() {
                    break;
                }
            }
        });
        Self {
            hub,
            settings,
            engines: HashMap::new(),
            updates: HashMap::new(),
            containers: vec![],
            images: vec![],
            volumes: vec![],
            networks: vec![],
            window_visible: false,
            away: false,
            poll_usage,
            watched: None,
            usage: None,
            busy: HashSet::new(),
            activity: vec![],
            jobs: vec![],
            tray: false,
            next_job: 0,
            expected_exits: HashSet::new(),
            pending: HashMap::new(),
            reading: HashSet::new(),
            _tasks: vec![events, usage, updates],
        }
    }

    // ---- Engines ----

    pub fn engine(&self, id: &str) -> EngineState {
        self.engines.get(id).cloned().unwrap_or_default()
    }

    /// What to call an engine.
    pub fn engine_name(&self, id: &str) -> String {
        self.settings.engine(id).map(|e| e.name.clone()).unwrap_or_else(|| id.to_string())
    }

    pub fn is_running(&self, id: &str) -> bool {
        self.engines.get(id).is_some_and(|e| e.status.is_running())
    }

    /// Running, and not another name for an engine that is listed already.
    fn is_listed(&self, id: &str) -> bool {
        self.engines.get(id).is_some_and(|e| e.status.is_running() && e.same_as.is_none())
    }

    /// The engines things can be made on: those turned on, leaving out second names for the same one.
    pub fn usable_engines(&self) -> Vec<EngineConfig> {
        self.settings.enabled_engines().filter(|e| self.engine(&e.id).same_as.is_none()).cloned().collect()
    }

    /// Whether a list with nothing in it may still fill up: an engine is connecting or being read.
    pub fn is_loading(&self, only: Option<&str>) -> bool {
        self.settings.enabled_engines().filter(|e| only.is_none_or(|o| o == e.id)).any(|e| {
            let s = self.engine(&e.id);
            s.status == EngineStatus::Connecting || (self.is_listed(&e.id) && !s.loaded)
        })
    }

    pub fn running_on(&self, engine: &str) -> usize {
        self.containers.iter().filter(|c| c.engine == engine && c.is_running()).count()
    }

    fn usage_to_read(&self) -> Option<(Docker, Key)> {
        if !self.on_screen() {
            return None;
        }
        let key = self.watched.clone().filter(|k| self.container(k).is_some_and(|c| c.is_running()))?;
        Some((self.hub.docker(&key.engine)?, key))
    }

    /// Reads a container's usage every few seconds while it is on screen, in place of any other, or
    /// stops when it is the one being read.
    pub fn watch_usage(&mut self, key: &Key, on: bool) {
        let watched = self.watched.as_ref() == Some(key);
        if watched != on {
            self.watched = on.then(|| key.clone());
            self.usage = None;
            let _ = self.poll_usage.unbounded_send(());
        }
    }

    /// Whether what the window draws can be seen. Reading usage, animations and frequent repaints
    /// stop while it can't; they don't depend on the focus, as the window may be beside another.
    pub fn on_screen(&self) -> bool {
        self.window_visible && !self.away
    }

    pub fn set_window_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        let was = self.on_screen();
        self.window_visible = visible;
        self.on_screen_changed(was, cx);
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn set_away(&mut self, away: bool, cx: &mut Context<Self>) {
        let was = self.on_screen();
        self.away = away;
        self.on_screen_changed(was, cx);
    }

    fn on_screen_changed(&mut self, was: bool, cx: &mut Context<Self>) {
        let now = self.on_screen();
        if now == was {
            return;
        }
        if now {
            let _ = self.poll_usage.unbounded_send(());
        }
        cx.notify();
    }

    /// Whether closing the last window leaves ContainerUI running in the tray.
    pub fn stays_in_tray(&self) -> bool {
        self.tray && self.settings.close_to_tray
    }

    pub fn container(&self, key: &Key) -> Option<&Container> {
        self.containers.iter().find(|c| c.id == key.id && c.engine == key.engine)
    }

    /// Containers created from an image.
    pub fn containers_using_image(&self, image: &Key) -> Vec<&Container> {
        self.containers.iter().filter(|c| c.engine == image.engine && c.image_id == image.id).collect()
    }

    fn on_hub(&mut self, ev: HubEvent, cx: &mut Context<Self>) {
        match ev {
            HubEvent::Status { engine, status, info } => {
                // A last word from an engine that was just turned off.
                if !self.settings.engine(&engine).is_some_and(|e| e.enabled) {
                    return;
                }
                let error = match &status {
                    EngineStatus::Error(e) => Some(e.clone()),
                    _ => None,
                };
                let running = status.is_running();
                let e = self.engines.entry(engine.clone()).or_default();
                e.status = status;
                if info.is_some() {
                    e.info = info;
                }
                if !running {
                    self.forget(&engine);
                }
                self.find_same(cx);
                if running {
                    // Exits that were expected before this have happened by now.
                    self.expected_exits.retain(|k| k.engine != engine);
                    self.refresh(&engine, Lists::ALL, cx);
                    self.check_updates_if_due(cx);
                }
                if let Some(e) = error {
                    let message = format!("{}: {e}", self.engine_name(&engine));
                    self.log(Tone::Error, message, cx);
                }
                cx.notify();
            }
            HubEvent::Engine { engine, event } => self.on_engine_event(&engine, event, cx),
        }
    }

    /// Drops what an engine listed: nothing can be done with it while the engine is away.
    fn forget(&mut self, engine: &str) {
        self.containers.retain(|c| c.engine != engine);
        self.images.retain(|i| i.engine != engine);
        self.volumes.retain(|v| v.engine != engine);
        self.networks.retain(|n| n.engine != engine);
        if let Some(e) = self.engines.get_mut(engine) {
            e.loaded = false;
            e.load_error = None;
        }
    }

    /// Finds running engines that are really one, so nothing is listed twice. The first in the
    /// settings is the one that stays.
    fn find_same(&mut self, cx: &mut Context<Self>) {
        let order: Vec<String> = self.settings.enabled_engines().map(|e| e.id.clone()).collect();
        let daemons: Vec<(String, String)> = order
            .iter()
            .filter(|id| self.is_running(id))
            .map(|id| (id.clone(), self.engine(id).info.map(|i| i.daemon_id).unwrap_or_default()))
            .collect();
        for (id, same_as) in same_daemons(&daemons) {
            let Some(e) = self.engines.get_mut(&id) else { continue };
            if e.same_as == same_as {
                continue;
            }
            e.same_as = same_as;
            if e.same_as.is_some() {
                self.forget(&id);
            } else {
                self.refresh(&id, Lists::ALL, cx);
            }
        }
        for id in order.iter().filter(|id| !self.is_running(id)).cloned().collect::<Vec<_>>() {
            if let Some(e) = self.engines.get_mut(&id) {
                e.same_as = None;
            }
        }
    }

    fn on_engine_event(&mut self, engine: &str, e: EngineEvent, cx: &mut Context<Self>) {
        if !self.is_listed(engine) {
            return;
        }
        let lists = match e.kind.as_str() {
            "container" => {
                if e.action == "die" {
                    self.on_exit(engine, &e, cx);
                }
                // exec and attach events fire constantly while a file browser or terminal is open.
                if e.action.starts_with("exec_") || e.action == "attach" || e.action.starts_with("health_status") {
                    return;
                }
                // Removing a container can free an image or volume for clean-up.
                let removed = e.action == "destroy";
                Lists { containers: true, images: removed, volumes: removed, networks: false }
            }
            "image" => Lists { images: true, ..Default::default() },
            "volume" => Lists { volumes: true, ..Default::default() },
            "network" => Lists { networks: true, ..Default::default() },
            _ => return,
        };
        self.refresh(engine, lists, cx);
    }

    fn on_exit(&mut self, engine: &str, e: &EngineEvent, cx: &mut Context<Self>) {
        let code: i64 = e.attributes.get("exitCode").and_then(|c| c.parse().ok()).unwrap_or(0);
        let expected = self.expected_exits.remove(&Key::new(engine, &e.id));
        if expected || code == 0 || !self.settings.notify_on_exit {
            return;
        }
        let name = e.name().unwrap_or(&e.id).to_string();
        let message = format!("{name} stopped unexpectedly (exit code {code}).");
        self.log(Tone::Warning, message.clone(), cx);
        cx.emit(Notice { tone: Tone::Warning, message, system: true });
    }

    /// Reloads an engine's lists shortly, merging requests that arrive together.
    pub fn refresh(&mut self, engine: &str, lists: Lists, cx: &mut Context<Self>) {
        self.pending.entry(engine.to_string()).or_default().merge(lists);
        if !self.reading.insert(engine.to_string()) {
            return;
        }
        let engine = engine.to_string();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(150)).await;
                let Ok(work) = this.update(cx, |this, _| {
                    let lists = this.pending.remove(&engine).unwrap_or_default();
                    let docker = this.hub.docker(&engine).filter(|_| lists.any() && this.is_listed(&engine));
                    if docker.is_none() {
                        this.reading.remove(&engine);
                    }
                    docker.map(|d| (d, lists))
                }) else {
                    return;
                };
                let Some((docker, lists)) = work else { return };
                let result = containerui_core::spawn(fetch(docker, lists)).await;
                let _ = this.update(cx, |this, cx| {
                    // It may have stopped while it was being read.
                    if this.is_listed(&engine) {
                        let error = match result {
                            Ok(f) => this.apply(&engine, f),
                            Err(e) => Some(e.to_string()),
                        };
                        if let Some(e) = this.engines.get_mut(&engine) {
                            e.loaded = true;
                            e.load_error = error;
                        }
                        // The container whose usage is shown may have started.
                        if this.watched.is_some() {
                            let _ = this.poll_usage.unbounded_send(());
                        }
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    /// Puts what an engine listed in place of what it listed before. Returns what went wrong, if anything.
    fn apply(&mut self, engine: &str, f: Fetched) -> Option<String> {
        let mut errors = vec![];
        macro_rules! take {
            ($list:ident, $name:expr) => {
                match f.$list {
                    Some(Ok(mut new)) => {
                        new.iter_mut().for_each(|x| x.engine = engine.to_string());
                        self.$list.retain(|x| x.engine != engine);
                        self.$list.extend(new);
                        self.$list.sort_by_key($name);
                    }
                    Some(Err(e)) => errors.push(e.to_string()),
                    None => {}
                }
            };
        }
        take!(containers, |c| c.name.to_lowercase());
        // Tagged images by name, then the untagged ones.
        take!(images, |i| (i.is_dangling(), i.repository.to_lowercase(), i.tag.clone()));
        // Named volumes first, then the ones the engine named.
        take!(volumes, |v| (v.is_anonymous(), v.name.to_lowercase()));
        // The networks people made first, then the engine's own.
        take!(networks, |n| (n.is_built_in(), n.name.to_lowercase()));
        errors.into_iter().next()
    }

    /// Looks at every engine again and reloads every list.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.hub.refresh();
        for e in self.settings.enabled_engines().map(|e| e.id.clone()).collect::<Vec<_>>() {
            self.refresh(&e, Lists::ALL, cx);
        }
    }

    pub fn start_engine(&mut self, id: &str, cx: &mut Context<Self>) {
        let (hub, name, id) = (self.hub.clone(), self.engine_name(id), id.to_string());
        let (job, _) = self.start_job(format!("Starting {name}"), cx);
        cx.spawn(async move |this, cx| {
            let r = hub.ensure_running(&id).await;
            let _ = this.update(cx, |this, cx| {
                this.finish_job(job, cx);
                if let Err(e) = r {
                    this.notify(Tone::Error, format!("Couldn't start {name}: {e}"), cx);
                }
            });
        })
        .detach();
    }

    pub fn restart_engine(&mut self, id: &str, cx: &mut Context<Self>) {
        let (hub, name, id) = (self.hub.clone(), self.engine_name(id), id.to_string());
        // Its containers go down with it, which was asked for.
        self.expected_exits.extend(self.containers.iter().filter(|c| c.engine == id && c.is_running()).map(|c| c.key()));
        let (job, _) = self.start_job(format!("Restarting {name}"), cx);
        cx.spawn(async move |this, cx| {
            let r = match hub.restart(&id).await {
                Ok(()) => hub.ensure_running(&id).await.map(|_| ()),
                Err(e) => Err(e),
            };
            let _ = this.update(cx, |this, cx| {
                this.finish_job(job, cx);
                match r {
                    Ok(()) => this.notify(Tone::Success, format!("{name} restarted."), cx),
                    Err(e) => this.notify(Tone::Error, format!("Couldn't restart {name}: {e}"), cx),
                }
            });
        })
        .detach();
    }

    pub fn save_settings(&mut self, settings: Settings, cx: &mut Context<Self>) {
        if settings.launch_at_login != self.settings.launch_at_login
            && let Err(e) = crate::login::set(settings.launch_at_login) {
                self.notify(Tone::Error, format!("Couldn't change whether ContainerUI starts at sign-in: {e}"), cx);
            }
        if let Err(e) = settings.save() {
            self.notify(Tone::Error, format!("Couldn't save settings: {e}"), cx);
        }
        let restyle = settings.appearance != self.settings.appearance;
        self.settings = settings;
        // Engines that were turned off leave nothing behind.
        for id in self.engines.keys().cloned().collect::<Vec<_>>() {
            if !self.settings.engine(&id).is_some_and(|e| e.enabled) {
                self.forget(&id);
                self.engines.remove(&id);
                self.updates.remove(&id);
            }
        }
        self.hub.apply_settings(&self.settings);
        self.find_same(cx);
        self.check_updates_if_due(cx);
        if restyle {
            crate::theme::apply(self.settings.appearance, cx);
        }
        cx.notify();
    }

    /// Remembers how a list was arranged. Nothing else depends on it, so the engines aren't told.
    pub fn save_layout(&mut self, list: &str, layout: ListLayout, cx: &mut Context<Self>) {
        if layout == ListLayout::default() {
            self.settings.lists.remove(list);
        } else {
            self.settings.lists.insert(list.into(), layout);
        }
        if let Err(e) = self.settings.save() {
            self.notify(Tone::Error, format!("Couldn't save settings: {e}"), cx);
        }
    }

    // ---- Engine updates ----

    pub fn update_state(&self, id: &str) -> Option<&UpdateState> {
        self.updates.get(id).map(|u| &u.state)
    }

    /// The newest version, when an engine has an update.
    pub fn update_available(&self, id: &str) -> Option<&str> {
        match self.update_state(id) {
            Some(UpdateState::Checked(UpdateCheck::Available { latest, .. })) => Some(latest),
            _ => None,
        }
    }

    pub fn updates_available(&self) -> usize {
        self.settings.enabled_engines().filter(|e| self.update_available(&e.id).is_some()).count()
    }

    /// Checks running engines that haven't been checked lately. One that isn't running is left alone,
    /// so checking never boots a virtual machine or a WSL distro.
    fn check_updates_if_due(&mut self, cx: &mut Context<Self>) {
        if !self.settings.check_updates {
            return;
        }
        for e in self.settings.enabled_engines().cloned().collect::<Vec<_>>() {
            let due = match self.updates.get(&e.id) {
                Some(u) if matches!(u.state, UpdateState::Checking | UpdateState::Updating) => false,
                Some(u) => u.checked.is_none_or(|t| chrono::Local::now() - t >= UPDATE_EVERY),
                None => true,
            };
            if due && self.is_listed(&e.id) {
                self.check_update(&e.id, cx);
            }
        }
    }

    fn check_update(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(engine) = self.settings.engine(id).cloned() else { return };
        self.updates.insert(id.to_string(), EngineUpdate { state: UpdateState::Checking, checked: None });
        cx.notify();
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            let r = containerui_core::run(async move { engine.check_update().await }).await;
            let _ = this.update(cx, |this, cx| {
                let state = match r {
                    Ok(c) => UpdateState::Checked(c),
                    Err(e) => UpdateState::Failed(e.to_string()),
                };
                this.updates.insert(id, EngineUpdate { state, checked: Some(chrono::Local::now()) });
                cx.notify();
            });
        })
        .detach();
    }

    /// Installs an engine's newest version, then checks again.
    pub fn update_engine(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(engine) = self.settings.engine(id).cloned() else { return };
        let name = engine.name.clone();
        let target = self.update_available(id).map(|latest| format!(" to {latest}")).unwrap_or_default();
        self.updates.insert(id.to_string(), EngineUpdate { state: UpdateState::Updating, checked: None });
        // Installing restarts the engine, and its containers with it.
        self.expected_exits.extend(self.containers.iter().filter(|c| c.engine == id && c.is_running()).map(|c| c.key()));
        let (job, progress) = self.start_job(format!("Updating {name}"), cx);
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            let r = containerui_core::run(async move { engine.update(move |step| progress.set(step, None)).await }).await;
            let _ = this.update(cx, |this, cx| {
                this.finish_job(job, cx);
                match r {
                    Ok(true) => this.notify(Tone::Success, format!("{name} updated{target}."), cx),
                    Ok(false) => this.notify(Tone::Success, format!("{name} was already up to date."), cx),
                    Err(e) => this.notify(Tone::Error, format!("Couldn't update {name}: {e}"), cx),
                }
                this.hub.refresh();
                this.check_update(&id, cx);
            });
        })
        .detach();
    }

    fn log(&mut self, tone: Tone, message: String, cx: &mut Context<Self>) {
        self.activity.insert(0, Activity { tone, message, at: chrono::Local::now() });
        self.activity.truncate(50);
        cx.notify();
    }

    pub fn clear_activity(&mut self, cx: &mut Context<Self>) {
        self.activity.clear();
        cx.notify();
    }

    /// Records a message and shows it in the window.
    pub fn notify(&mut self, tone: Tone, message: String, cx: &mut Context<Self>) {
        self.log(tone, message.clone(), cx);
        cx.emit(Notice { tone, message, system: false });
    }

    // ---- Jobs ----

    /// Lists work under Activity until [`Self::finish_job`]. Returns its ID and a way to report progress.
    pub fn start_job(&mut self, title: impl Into<String>, cx: &mut Context<Self>) -> (u64, JobProgress) {
        let id = self.next_job;
        self.next_job += 1;
        self.jobs.insert(0, Job { id, title: title.into(), detail: String::new(), progress: None });
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<(String, Option<f32>)>();
        cx.spawn(async move |this, cx| {
            while let Some(mut update) = rx.next().await {
                // Pulls report many times a second; only the latest matters.
                while let Ok(next) = rx.try_recv() {
                    update = next;
                }
                let alive = this.update(cx, |this, cx| {
                    if let Some(job) = this.jobs.iter_mut().find(|j| j.id == id) {
                        (job.detail, job.progress) = update;
                        if this.on_screen() {
                            cx.notify();
                        }
                    }
                });
                if alive.is_err() {
                    break;
                }
                cx.background_executor().timer(Duration::from_millis(100)).await;
            }
        })
        .detach();
        cx.notify();
        (id, JobProgress(tx))
    }

    pub fn finish_job(&mut self, id: u64, cx: &mut Context<Self>) {
        self.jobs.retain(|j| j.id != id);
        cx.notify();
    }

    /// Whether something is being done to a thing on an engine.
    pub fn is_busy(&self, key: &Key) -> bool {
        self.busy.contains(key)
    }

    /// Runs an operation on an engine in the background and lists it under Activity. `key` says on
    /// which engine, and what is busy meanwhile; a returned message is shown on success.
    pub fn perform<F, Fut>(&mut self, key: Key, title: impl Into<String>, failure: impl Into<String>, op: F, cx: &mut Context<Self>)
    where
        F: FnOnce(Docker) -> Fut + Send + 'static,
        Fut: Future<Output = anyhow::Result<Option<String>>> + Send + 'static,
    {
        self.perform_tracked(key, title, failure, move |d, _| op(d), cx);
    }

    /// [`Self::perform`], for an operation that reports its progress.
    pub fn perform_tracked<F, Fut>(&mut self, key: Key, title: impl Into<String>, failure: impl Into<String>, op: F, cx: &mut Context<Self>)
    where
        F: FnOnce(Docker, JobProgress) -> Fut + Send + 'static,
        Fut: Future<Output = anyhow::Result<Option<String>>> + Send + 'static,
    {
        let failure = failure.into();
        let Some(docker) = self.hub.docker(&key.engine) else {
            self.notify(Tone::Error, format!("{failure}: {} isn't running.", self.engine_name(&key.engine)), cx);
            return;
        };
        let (job, progress) = self.start_job(title, cx);
        self.busy.insert(key.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let r = containerui_core::run(async move { op(docker, progress).await }).await;
            let _ = this.update(cx, |this, cx| {
                this.busy.remove(&key);
                this.finish_job(job, cx);
                match r {
                    Ok(Some(msg)) => this.notify(Tone::Success, msg, cx),
                    Ok(None) => {}
                    Err(e) => this.notify(Tone::Error, format!("{failure}: {e}"), cx),
                }
                this.refresh(&key.engine, Lists::ALL, cx);
                cx.notify();
            });
        })
        .detach();
    }

    // ---- Container actions ----

    pub fn start_container(&mut self, key: &Key, cx: &mut Context<Self>) {
        let (id, name) = (key.id.clone(), self.name_of(key));
        self.perform(key.clone(), format!("Starting {name}"), format!("Couldn't start {name}"), move |d| async move { api::start_container(&d, &id).await.map(|_| None) }, cx);
    }

    pub fn stop_container(&mut self, key: &Key, cx: &mut Context<Self>) {
        self.expected_exits.insert(key.clone());
        let (id, name) = (key.id.clone(), self.name_of(key));
        self.perform(key.clone(), format!("Stopping {name}"), format!("Couldn't stop {name}"), move |d| async move { api::stop_container(&d, &id).await.map(|_| None) }, cx);
    }

    pub fn restart_container(&mut self, key: &Key, cx: &mut Context<Self>) {
        self.expected_exits.insert(key.clone());
        let (id, name) = (key.id.clone(), self.name_of(key));
        self.perform(
            key.clone(),
            format!("Restarting {name}"),
            format!("Couldn't restart {name}"),
            move |d| async move { api::restart_container(&d, &id).await.map(|_| Some(format!("{name} restarted."))) },
            cx,
        );
    }

    pub fn remove_container(&mut self, key: &Key, cx: &mut Context<Self>) {
        self.expected_exits.insert(key.clone());
        let (id, name) = (key.id.clone(), self.name_of(key));
        self.perform(key.clone(), format!("Deleting {name}"), format!("Couldn't delete {name}"), move |d| async move {
            api::remove_container(&d, &id, true).await.map(|_| Some(format!("{name} deleted.")))
        }, cx);
    }

    /// Does something to every container of a Compose project on one engine.
    pub fn compose(&mut self, engine: &str, project: &str, action: ComposeAction, cx: &mut Context<Self>) {
        let project = project.to_string();
        if matches!(action, ComposeAction::Stop | ComposeAction::Down | ComposeAction::Restart) {
            self.expected_exits.extend(self.containers.iter().filter(|c| c.engine == engine && c.compose_project() == Some(project.as_str())).map(|c| c.key()));
        }
        let failure = format!("Couldn't {} {project}", action.verb());
        let title = format!("{} {project}", action.doing());
        self.perform(Key::new(engine, format!("project:{project}")), title, failure, move |d| async move {
            match action {
                ComposeAction::Start => api::compose_start(&d, &project).await.map(|_| None),
                ComposeAction::Stop => api::compose_stop(&d, &project).await.map(|_| None),
                ComposeAction::Restart => api::compose_restart(&d, &project).await.map(|_| Some(format!("{project} restarted."))),
                ComposeAction::Down => api::compose_down(&d, &project).await.map(|_| Some(format!("{project} was taken down."))),
            }
        }, cx);
    }

    fn name_of(&self, key: &Key) -> String {
        self.container(key).map(|c| c.name.clone()).unwrap_or_else(|| key.id.chars().take(12).collect())
    }

    pub fn open_terminal(&mut self, key: &Key, cx: &mut Context<Self>) {
        let Some(engine) = self.settings.engine(&key.engine).cloned() else { return };
        let shells = self.settings.shell_list();
        let name = self.name_of(key);
        if let Err(e) = engine.open_terminal(&key.id, &shells, &name) {
            self.notify(Tone::Error, format!("Couldn't open a terminal: {e}"), cx);
        }
    }
}

/// For each running engine, given with its daemon's ID, the earlier one that is the same daemon.
fn same_daemons(engines: &[(String, String)]) -> Vec<(String, Option<String>)> {
    engines
        .iter()
        .enumerate()
        .map(|(ix, (id, daemon))| {
            let first = engines[..ix].iter().find(|(_, d)| !daemon.is_empty() && d == daemon).map(|(id, _)| id.clone());
            (id.clone(), first)
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComposeAction {
    Start,
    Stop,
    Restart,
    Down,
}

impl ComposeAction {
    fn doing(self) -> &'static str {
        match self {
            Self::Start => "Starting",
            Self::Stop => "Stopping",
            Self::Restart => "Restarting",
            Self::Down => "Taking down",
        }
    }

    fn verb(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
            Self::Down => "take down",
        }
    }
}

struct Fetched {
    containers: Option<anyhow::Result<Vec<Container>>>,
    images: Option<anyhow::Result<Vec<Image>>>,
    volumes: Option<anyhow::Result<Vec<Volume>>>,
    networks: Option<anyhow::Result<Vec<Network>>>,
}

async fn fetch(d: Docker, l: Lists) -> Fetched {
    let (containers, images, volumes, networks) = futures::join!(
        async { if l.containers { Some(api::list_containers(&d).await) } else { None } },
        async { if l.images { Some(api::list_images(&d).await) } else { None } },
        async { if l.volumes { Some(api::list_volumes(&d).await) } else { None } },
        async { if l.networks { Some(api::list_networks(&d).await) } else { None } },
    );
    Fetched { containers, images, volumes, networks }
}

#[cfg(test)]
mod tests {
    use super::same_daemons;

    #[test]
    fn one_docker_reached_two_ways_is_listed_once() {
        let e = |id: &str, daemon: &str| (id.to_string(), daemon.to_string());
        let got = same_daemons(&[e("wsl", "a"), e("desktop", "a"), e("podman", ""), e("other", "")]);
        assert_eq!(got.iter().map(|(_, same)| same.as_deref()).collect::<Vec<_>>(), [None, Some("wsl"), None, None]);
    }
}
