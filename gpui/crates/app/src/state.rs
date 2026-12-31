//! Everything the screens show about the selected engine, kept up to date from its live events.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::time::Duration;

use containerui_core::hub::{EngineStatus, Hub, HubEvent};
use containerui_core::model::*;
use containerui_core::model::Image;
use containerui_core::settings::Settings;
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

#[derive(Clone, Debug, PartialEq)]
pub enum JobState {
    Running,
    Done,
    Failed(String),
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
    pub state: JobState,
    pub started: chrono::DateTime<chrono::Local>,
    pub ended: Option<chrono::DateTime<chrono::Local>>,
}

/// Reports how a job is going. It can be moved to the engine's runtime and used from there.
#[derive(Clone)]
pub struct JobProgress(futures::channel::mpsc::UnboundedSender<(String, Option<f32>)>);

impl JobProgress {
    pub fn set(&self, detail: impl Into<String>, progress: Option<f32>) {
        let _ = self.0.unbounded_send((detail.into(), progress));
    }
}

/// How many finished jobs the Tasks list keeps.
const KEEP_FINISHED: usize = 50;

/// Asks the window to show a notification.
#[derive(Clone, Debug)]
pub struct Notice {
    pub tone: Tone,
    pub message: String,
    /// Also show it as an OS notification.
    pub system: bool,
}

pub struct AppState {
    pub hub: Hub,
    pub settings: Settings,
    pub status: EngineStatus,
    pub info: Option<EngineInfo>,
    pub reachable: HashMap<String, bool>,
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
    pub usage: HashMap<String, Usage>,
    pub loaded: bool,
    pub load_error: Option<String>,
    /// Keys of things with an operation in flight, such as a container ID.
    pub busy: HashSet<String>,
    pub activity: Vec<Activity>,
    pub unread: usize,
    /// Long-running work, newest first.
    pub jobs: Vec<Job>,
    /// Whether the tray icon is showing, so closing the window can leave ContainerUI running in it.
    pub tray: bool,
    next_job: u64,
    /// Containers the user stopped, so their exit isn't reported as unexpected.
    expected_exits: HashSet<String>,
    pending: Lists,
    refresh_task: Option<Task<()>>,
    _tasks: Vec<Task<()>>,
}

impl EventEmitter<Notice> for AppState {}

impl AppState {
    pub fn new(settings: Settings, cx: &mut Context<Self>) -> Self {
        let (hub, mut rx) = Hub::new(settings.clone());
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
                futures::future::select(cx.background_executor().timer(Duration::from_secs(5)), poll.next()).await;
                let Ok(work) = this.update(cx, |this, _| {
                    if !this.on_screen() {
                        return (None, Vec::new());
                    }
                    let ids: Vec<String> = this.containers.iter().filter(|c| c.is_running()).map(|c| c.id.clone()).collect();
                    (this.hub.docker(), ids)
                }) else {
                    break;
                };
                let (Some(docker), ids) = work else { continue };
                if ids.is_empty() {
                    let _ = this.update(cx, |this, cx| {
                        if !this.usage.is_empty() {
                            this.usage.clear();
                            cx.notify();
                        }
                    });
                    continue;
                }
                let result = containerui_core::spawn(async move {
                    let reads = ids.iter().map(|id| {
                        let d = docker.clone();
                        async move { (id.clone(), api::usage(&d, id).await.ok()) }
                    });
                    futures::future::join_all(reads).await
                })
                .await;
                if let Ok(list) = result {
                    let _ = this.update(cx, |this, cx| {
                        this.usage = list.into_iter().filter_map(|(id, u)| u.map(|u| (id, u))).collect();
                        cx.notify();
                    });
                }
            }
        });
        Self {
            hub,
            settings,
            status: EngineStatus::Connecting,
            info: None,
            reachable: HashMap::new(),
            containers: vec![],
            images: vec![],
            volumes: vec![],
            networks: vec![],
            window_visible: false,
            away: false,
            poll_usage,
            usage: HashMap::new(),
            loaded: false,
            load_error: None,
            busy: HashSet::new(),
            activity: vec![],
            unread: 0,
            jobs: vec![],
            tray: false,
            next_job: 0,
            expected_exits: HashSet::new(),
            pending: Lists::default(),
            refresh_task: None,
            _tasks: vec![events, usage],
        }
    }

    pub fn is_running(&self) -> bool {
        self.status == EngineStatus::Running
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

    pub fn current_engine(&self) -> Option<containerui_core::engine::EngineConfig> {
        self.hub.current()
    }

    pub fn container(&self, id: &str) -> Option<&Container> {
        self.containers.iter().find(|c| c.id == id)
    }

    pub fn running_count(&self) -> usize {
        self.containers.iter().filter(|c| c.is_running()).count()
    }

    pub fn images_size(&self) -> i64 {
        let mut seen = HashSet::new();
        self.images.iter().filter(|i| seen.insert(i.id.clone())).map(|i| i.size).sum()
    }

    /// Containers created from an image, by image ID.
    pub fn containers_using_image(&self, image_id: &str) -> Vec<&Container> {
        self.containers.iter().filter(|c| c.image_id == image_id).collect()
    }

    fn on_hub(&mut self, ev: HubEvent, cx: &mut Context<Self>) {
        match ev {
            HubEvent::Status { status, info, .. } => {
                let was_running = self.is_running();
                if let Some(info) = info {
                    self.info = Some(info);
                }
                self.status = status;
                if self.is_running() && !was_running {
                    self.refresh(Lists::ALL, cx);
                }
                if !self.is_running() {
                    self.usage.clear();
                }
                if let EngineStatus::Error(e) = &self.status {
                    let e = e.clone();
                    self.log(Tone::Error, e, cx);
                }
                cx.notify();
            }
            HubEvent::Reachable(map) => {
                self.reachable = map;
                cx.notify();
            }
            HubEvent::Engine(e) => self.on_engine_event(e, cx),
        }
    }

    fn on_engine_event(&mut self, e: EngineEvent, cx: &mut Context<Self>) {
        let lists = match e.kind.as_str() {
            "container" => {
                if e.action == "die" {
                    self.on_exit(&e, cx);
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
        self.refresh(lists, cx);
    }

    fn on_exit(&mut self, e: &EngineEvent, cx: &mut Context<Self>) {
        let code: i64 = e.attributes.get("exitCode").and_then(|c| c.parse().ok()).unwrap_or(0);
        let expected = self.expected_exits.remove(&e.id);
        if expected || code == 0 || !self.settings.notify_on_exit {
            return;
        }
        let name = e.name().unwrap_or(&e.id).to_string();
        let message = format!("{name} stopped unexpectedly (exit code {code}).");
        self.log(Tone::Warning, message.clone(), cx);
        cx.emit(Notice { tone: Tone::Warning, message, system: true });
    }

    /// Reloads lists shortly, merging requests that arrive together.
    pub fn refresh(&mut self, lists: Lists, cx: &mut Context<Self>) {
        self.pending.merge(lists);
        if self.refresh_task.is_some() {
            return;
        }
        self.refresh_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(150)).await;
            let Ok((docker, lists)) = this.update(cx, |this, _| (this.hub.docker(), std::mem::take(&mut this.pending))) else {
                return;
            };
            let Some(docker) = docker else {
                let _ = this.update(cx, |this, _| this.refresh_task = None);
                return;
            };
            let result = containerui_core::spawn(fetch(docker, lists)).await;
            let _ = this.update(cx, |this, cx| {
                this.refresh_task = None;
                match result {
                    Ok(f) => this.apply(f),
                    Err(e) => this.load_error = Some(e.to_string()),
                }
                this.loaded = true;
                cx.notify();
                if this.pending.any() {
                    let p = std::mem::take(&mut this.pending);
                    this.refresh(p, cx);
                }
            });
        }));
    }

    fn apply(&mut self, f: Fetched) {
        let mut errors = vec![];
        if let Some(r) = f.containers {
            match r {
                Ok(v) => self.containers = v,
                Err(e) => errors.push(e),
            }
        }
        if let Some(r) = f.images {
            match r {
                Ok(v) => self.images = v,
                Err(e) => errors.push(e),
            }
        }
        if let Some(r) = f.volumes {
            match r {
                Ok(v) => self.volumes = v,
                Err(e) => errors.push(e),
            }
        }
        if let Some(r) = f.networks {
            match r {
                Ok(v) => self.networks = v,
                Err(e) => errors.push(e),
            }
        }
        self.load_error = errors.into_iter().next().map(|e| e.to_string());
    }

    /// Re-checks the engine and reloads every list.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.hub.refresh();
        self.refresh(Lists::ALL, cx);
    }

    pub fn select_engine(&mut self, id: &str, cx: &mut Context<Self>) {
        self.containers.clear();
        self.images.clear();
        self.volumes.clear();
        self.networks.clear();
        self.usage.clear();
        self.info = None;
        self.loaded = false;
        self.hub.select(id);
        cx.notify();
    }

    pub fn start_engine(&mut self, cx: &mut Context<Self>) {
        let hub = self.hub.clone();
        let name = self.current_engine().map(|e| e.name).unwrap_or_default();
        let (job, _) = self.start_job(format!("Starting {name}"), cx);
        cx.spawn(async move |this, cx| {
            let r = hub.start_current().await;
            let _ = this.update(cx, |this, cx| {
                this.finish_job(job, r.as_ref().map(|_| ()).map_err(|e| e.to_string()), cx);
                if let Err(e) = r {
                    this.notify(Tone::Error, format!("Couldn't start {name}: {e}"), cx);
                }
            });
        })
        .detach();
    }

    pub fn restart_engine(&mut self, cx: &mut Context<Self>) {
        let hub = self.hub.clone();
        let name = self.current_engine().map(|e| e.name).unwrap_or_default();
        let (job, _) = self.start_job(format!("Restarting {name}"), cx);
        cx.spawn(async move |this, cx| {
            let r = hub.restart_current().await;
            let _ = this.update(cx, |this, cx| {
                this.finish_job(job, r.as_ref().map(|_| ()).map_err(|e| e.to_string()), cx);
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
        self.hub.apply_settings(settings.clone());
        let restyle = settings.appearance != self.settings.appearance;
        self.settings = settings;
        if restyle {
            crate::theme::apply(self.settings.appearance, cx);
        }
        cx.notify();
    }

    fn log(&mut self, tone: Tone, message: String, cx: &mut Context<Self>) {
        self.activity.insert(0, Activity { tone, message, at: chrono::Local::now() });
        self.activity.truncate(50);
        self.unread += 1;
        cx.notify();
    }

    /// Records a message and shows it in the window.
    pub fn notify(&mut self, tone: Tone, message: String, cx: &mut Context<Self>) {
        self.log(tone, message.clone(), cx);
        cx.emit(Notice { tone, message, system: false });
    }

    pub fn mark_read(&mut self, cx: &mut Context<Self>) {
        self.unread = 0;
        cx.notify();
    }

    // ---- Jobs ----

    /// Adds a running job to the Tasks list, and returns its ID and a way to report progress.
    pub fn start_job(&mut self, title: impl Into<String>, cx: &mut Context<Self>) -> (u64, JobProgress) {
        let id = self.next_job;
        self.next_job += 1;
        self.jobs.insert(0, Job { id, title: title.into(), detail: String::new(), progress: None, state: JobState::Running, started: chrono::Local::now(), ended: None });
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<(String, Option<f32>)>();
        cx.spawn(async move |this, cx| {
            while let Some(mut update) = rx.next().await {
                // Pulls report many times a second; only the latest matters.
                while let Ok(next) = rx.try_recv() {
                    update = next;
                }
                let alive = this.update(cx, |this, cx| {
                    if let Some(job) = this.jobs.iter_mut().find(|j| j.id == id && j.state == JobState::Running) {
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

    pub fn finish_job(&mut self, id: u64, result: Result<(), String>, cx: &mut Context<Self>) {
        if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) {
            job.state = match result {
                Ok(()) => JobState::Done,
                Err(e) => JobState::Failed(e),
            };
            job.ended = Some(chrono::Local::now());
            job.progress = None;
            job.detail.clear();
        }
        let mut finished = 0;
        self.jobs.retain(|j| j.state == JobState::Running || {
            finished += 1;
            finished <= KEEP_FINISHED
        });
        cx.notify();
    }

    pub fn running_jobs(&self) -> usize {
        self.jobs.iter().filter(|j| j.state == JobState::Running).count()
    }

    pub fn clear_finished_jobs(&mut self, cx: &mut Context<Self>) {
        self.jobs.retain(|j| j.state == JobState::Running);
        cx.notify();
    }

    /// Runs an engine operation in the background and lists it under Tasks. `key` marks what is
    /// busy; a returned message is shown on success.
    pub fn perform<F, Fut>(&mut self, key: impl Into<String>, title: impl Into<String>, failure: impl Into<String>, op: F, cx: &mut Context<Self>)
    where
        F: FnOnce(Docker) -> Fut + Send + 'static,
        Fut: Future<Output = anyhow::Result<Option<String>>> + Send + 'static,
    {
        self.perform_tracked(key, title, failure, move |d, _| op(d), cx);
    }

    /// [`Self::perform`], for an operation that reports its progress.
    pub fn perform_tracked<F, Fut>(&mut self, key: impl Into<String>, title: impl Into<String>, failure: impl Into<String>, op: F, cx: &mut Context<Self>)
    where
        F: FnOnce(Docker, JobProgress) -> Fut + Send + 'static,
        Fut: Future<Output = anyhow::Result<Option<String>>> + Send + 'static,
    {
        let key = key.into();
        let failure = failure.into();
        let Some(docker) = self.hub.docker() else {
            self.notify(Tone::Error, format!("{failure}: the engine isn't running."), cx);
            return;
        };
        let (job, progress) = self.start_job(title, cx);
        self.busy.insert(key.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let r = containerui_core::run(async move { op(docker, progress).await }).await;
            let _ = this.update(cx, |this, cx| {
                this.busy.remove(&key);
                this.finish_job(job, r.as_ref().map(|_| ()).map_err(|e| e.to_string()), cx);
                match r {
                    Ok(Some(msg)) => this.notify(Tone::Success, msg, cx),
                    Ok(None) => {}
                    Err(e) => this.notify(Tone::Error, format!("{failure}: {e}"), cx),
                }
                this.refresh(Lists::ALL, cx);
                cx.notify();
            });
        })
        .detach();
    }

    // ---- Container actions ----

    pub fn start_container(&mut self, id: &str, cx: &mut Context<Self>) {
        let (id, name) = (id.to_string(), self.name_of(id));
        self.perform(id.clone(), format!("Starting {name}"), format!("Couldn't start {name}"), move |d| async move { api::start_container(&d, &id).await.map(|_| None) }, cx);
    }

    pub fn stop_container(&mut self, id: &str, cx: &mut Context<Self>) {
        self.expected_exits.insert(id.to_string());
        let (id, name) = (id.to_string(), self.name_of(id));
        self.perform(id.clone(), format!("Stopping {name}"), format!("Couldn't stop {name}"), move |d| async move { api::stop_container(&d, &id).await.map(|_| None) }, cx);
    }

    pub fn restart_container(&mut self, id: &str, cx: &mut Context<Self>) {
        self.expected_exits.insert(id.to_string());
        let (id, name) = (id.to_string(), self.name_of(id));
        self.perform(
            id.clone(),
            format!("Restarting {name}"),
            format!("Couldn't restart {name}"),
            move |d| async move { api::restart_container(&d, &id).await.map(|_| Some(format!("{name} restarted."))) },
            cx,
        );
    }

    pub fn remove_container(&mut self, id: &str, cx: &mut Context<Self>) {
        self.expected_exits.insert(id.to_string());
        let (id, name) = (id.to_string(), self.name_of(id));
        self.perform(id.clone(), format!("Deleting {name}"), format!("Couldn't delete {name}"), move |d| async move {
            api::remove_container(&d, &id, true).await.map(|_| Some(format!("{name} deleted.")))
        }, cx);
    }

    pub fn compose(&mut self, project: &str, action: ComposeAction, cx: &mut Context<Self>) {
        let project = project.to_string();
        if matches!(action, ComposeAction::Stop | ComposeAction::Down | ComposeAction::Restart) {
            for c in self.containers.iter().filter(|c| c.compose_project() == Some(project.as_str())) {
                self.expected_exits.insert(c.id.clone());
            }
        }
        let key = format!("project:{project}");
        let failure = format!("Couldn't {} {project}", action.verb());
        let title = format!("{} {project}", action.doing());
        self.perform(key, title, failure, move |d| async move {
            match action {
                ComposeAction::Start => api::compose_start(&d, &project).await.map(|_| None),
                ComposeAction::Stop => api::compose_stop(&d, &project).await.map(|_| None),
                ComposeAction::Restart => api::compose_restart(&d, &project).await.map(|_| Some(format!("{project} restarted."))),
                ComposeAction::Down => api::compose_down(&d, &project).await.map(|_| Some(format!("{project} was taken down."))),
            }
        }, cx);
    }

    fn name_of(&self, id: &str) -> String {
        self.container(id).map(|c| c.name.clone()).unwrap_or_else(|| id[..id.len().min(12)].to_string())
    }

    pub fn open_terminal(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(engine) = self.current_engine() else { return };
        let shells = self.settings.shell_list();
        let name = self.name_of(id);
        if let Err(e) = engine.open_terminal(id, &shells, &name) {
            self.notify(Tone::Error, format!("Couldn't open a terminal: {e}"), cx);
        }
    }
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
