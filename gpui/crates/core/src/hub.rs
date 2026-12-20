//! Owns the selected engine: checks whether it is reachable, relays its live events, and starts or restarts it.
//! Updates arrive on the channel returned by [`Hub::new`].

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use bollard::Docker;
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use crate::engine::{EngineConfig, connect};
use crate::model::{EngineEvent, EngineInfo};
use crate::settings::Settings;
use crate::{api, spawn};

const POLL: Duration = Duration::from_secs(4);
const STARTUP_GRACE: Duration = Duration::from_secs(180);

#[derive(Clone, Debug, PartialEq)]
pub enum EngineStatus {
    Connecting,
    Running,
    /// Not reachable, with a reason when there is something specific to say.
    Stopped(Option<String>),
    Starting,
    Restarting,
    Error(String),
}

impl EngineStatus {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Connecting => "Connecting",
            Self::Running => "Running",
            Self::Stopped(_) => "Stopped",
            Self::Starting => "Starting",
            Self::Restarting => "Restarting",
            Self::Error(_) => "Error",
        }
    }
}

#[derive(Clone, Debug)]
pub enum HubEvent {
    /// The selected engine's state changed.
    Status { engine: String, status: EngineStatus, info: Option<EngineInfo> },
    /// Whether each enabled engine answered.
    Reachable(HashMap<String, bool>),
    /// Something changed in the engine: a container started, an image was removed, and so on.
    Engine(EngineEvent),
}

struct Inner {
    settings: Settings,
    current: Option<EngineConfig>,
    docker: Option<Docker>,
    status: EngineStatus,
    busy: bool,
    auto_start_pending: bool,
    starting_since: Option<Instant>,
    reachable: HashMap<String, bool>,
    task: Option<JoinHandle<()>>,
    generation: u64,
}

#[derive(Clone)]
pub struct Hub {
    inner: Arc<Mutex<Inner>>,
    poke: Arc<Notify>,
    tx: UnboundedSender<HubEvent>,
}

impl Hub {
    pub fn new(settings: Settings) -> (Self, UnboundedReceiver<HubEvent>) {
        let (tx, rx) = unbounded();
        let current = settings
            .engine(&settings.default_engine)
            .filter(|e| e.enabled)
            .or_else(|| settings.enabled_engines().next())
            .cloned();
        let hub = Self {
            inner: Arc::new(Mutex::new(Inner {
                auto_start_pending: settings.start_engine,
                settings,
                current,
                docker: None,
                status: EngineStatus::Connecting,
                busy: false,
                starting_since: None,
                reachable: HashMap::new(),
                task: None,
                generation: 0,
            })),
            poke: Arc::new(Notify::new()),
            tx,
        };
        hub.restart_loop();
        (hub, rx)
    }

    pub fn current(&self) -> Option<EngineConfig> {
        self.inner.lock().unwrap().current.clone()
    }

    pub fn status(&self) -> EngineStatus {
        self.inner.lock().unwrap().status.clone()
    }

    /// A client for the selected engine, once it has answered.
    pub fn docker(&self) -> Option<Docker> {
        self.inner.lock().unwrap().docker.clone()
    }

    pub fn require_docker(&self) -> Result<Docker> {
        self.docker().ok_or_else(|| anyhow!("The engine isn't running."))
    }

    pub fn settings(&self) -> Settings {
        self.inner.lock().unwrap().settings.clone()
    }

    pub fn select(&self, id: &str) {
        {
            let mut i = self.inner.lock().unwrap();
            let Some(cfg) = i.settings.engine(id).cloned() else { return };
            if i.current.as_ref().is_some_and(|c| c.id == cfg.id) {
                return;
            }
            i.current = Some(cfg);
            i.docker = None;
            i.starting_since = None;
        }
        self.set_status(EngineStatus::Connecting, None);
        self.restart_loop();
    }

    pub fn apply_settings(&self, settings: Settings) {
        {
            let mut i = self.inner.lock().unwrap();
            let current_id = i.current.as_ref().map(|c| c.id.clone());
            let next = current_id
                .and_then(|id| settings.engine(&id).filter(|e| e.enabled).cloned())
                .or_else(|| settings.engine(&settings.default_engine).filter(|e| e.enabled).cloned())
                .or_else(|| settings.enabled_engines().next().cloned());
            let changed = next != i.current;
            i.settings = settings;
            if !changed {
                return;
            }
            i.current = next;
            i.docker = None;
        }
        self.set_status(EngineStatus::Connecting, None);
        self.restart_loop();
    }

    /// Checks the engine now instead of waiting for the next poll.
    pub fn refresh(&self) {
        self.poke.notify_one();
    }

    pub async fn start_current(&self) -> Result<()> {
        self.run_command(EngineStatus::Starting, false).await
    }

    pub async fn restart_current(&self) -> Result<()> {
        self.run_command(EngineStatus::Restarting, true).await
    }

    async fn run_command(&self, state: EngineStatus, restart: bool) -> Result<()> {
        let cfg = self.current().ok_or_else(|| anyhow!("No engine is selected."))?;
        self.inner.lock().unwrap().busy = true;
        self.set_status(state, None);
        let this = self.clone();
        let result = crate::run(async move { if restart { cfg.restart().await } else { cfg.start().await } }).await;
        {
            let mut i = this.inner.lock().unwrap();
            i.busy = false;
            i.starting_since = Some(Instant::now());
            if restart {
                i.docker = None;
            }
        }
        match &result {
            Ok(()) => self.set_status(EngineStatus::Starting, None),
            Err(e) => self.set_status(EngineStatus::Error(e.to_string()), None),
        }
        self.refresh();
        result
    }

    fn set_status(&self, status: EngineStatus, info: Option<EngineInfo>) {
        let engine = {
            let mut i = self.inner.lock().unwrap();
            if i.status == status && info.is_none() {
                return;
            }
            i.status = status.clone();
            i.current.as_ref().map(|c| c.id.clone()).unwrap_or_default()
        };
        let _ = self.tx.unbounded_send(HubEvent::Status { engine, status, info });
    }

    fn restart_loop(&self) {
        let this = self.clone();
        let mut i = self.inner.lock().unwrap();
        if let Some(t) = i.task.take() {
            t.abort();
        }
        i.generation += 1;
        let generation = i.generation;
        i.task = Some(spawn(async move { this.run_loop(generation).await }));
    }

    async fn run_loop(&self, generation: u64) {
        let others = self.clone();
        spawn(async move { others.check_others().await });
        loop {
            if self.inner.lock().unwrap().generation != generation {
                return;
            }
            self.check_once().await;
            let _ = tokio::time::timeout(POLL, self.poke.notified()).await;
        }
    }

    async fn check_once(&self) {
        let (cfg, busy, docker) = {
            let i = self.inner.lock().unwrap();
            (i.current.clone(), i.busy, i.docker.clone())
        };
        let Some(cfg) = cfg else {
            self.set_status(EngineStatus::Error("No engines are turned on. Turn one on under Engines.".into()), None);
            return;
        };
        if busy {
            return;
        }
        let docker = match docker {
            Some(d) => d,
            None => match connect(&cfg) {
                Ok(d) => d,
                Err(e) => {
                    self.set_status(EngineStatus::Error(e.to_string()), None);
                    return;
                }
            },
        };
        if api::ping(&docker).await {
            self.inner.lock().unwrap().reachable.insert(cfg.id.clone(), true);
            // Older engines (and Podman) speak an older API version; agree on one both sides know.
            let docker = docker.clone().negotiate_version().await.unwrap_or(docker);
            let info = api::engine_info(&docker).await.ok();
            {
                let mut i = self.inner.lock().unwrap();
                i.docker = Some(docker.clone());
                i.auto_start_pending = false;
                i.starting_since = None;
            }
            self.set_status(EngineStatus::Running, info);
            let mut events = Box::pin(api::events(&docker));
            while let Some(Ok(ev)) = events.next().await {
                let _ = self.tx.unbounded_send(HubEvent::Engine(ev));
            }
            // The event stream ended: the engine went away. The next check says how.
            self.inner.lock().unwrap().docker = None;
            return;
        }

        let (status, starting_since, auto_start, default_engine) = {
            let mut i = self.inner.lock().unwrap();
            i.reachable.insert(cfg.id.clone(), false);
            i.docker = None;
            (i.status.clone(), i.starting_since, i.auto_start_pending, i.settings.default_engine.clone())
        };
        let starting = matches!(status, EngineStatus::Starting | EngineStatus::Restarting)
            && starting_since.is_some_and(|t| t.elapsed() < STARTUP_GRACE);
        if starting {
            return;
        }
        if auto_start && cfg.id == default_engine {
            self.inner.lock().unwrap().auto_start_pending = false;
            let this = self.clone();
            spawn(async move {
                let _ = this.start_current().await;
            });
        } else if !matches!(status, EngineStatus::Error(_) | EngineStatus::Stopped(Some(_))) {
            let why = cfg.diagnose().await;
            self.set_status(EngineStatus::Stopped(why), None);
        }
    }

    async fn check_others(&self) {
        let (engines, current) = {
            let i = self.inner.lock().unwrap();
            (i.settings.enabled_engines().cloned().collect::<Vec<_>>(), i.current.as_ref().map(|c| c.id.clone()))
        };
        let checks = engines.into_iter().filter(|e| Some(&e.id) != current.as_ref()).map(|e| async move {
            let ok = match connect(&e) {
                Ok(d) => api::ping(&d).await,
                Err(_) => false,
            };
            (e.id, ok)
        });
        let results = futures::future::join_all(checks).await;
        let map = {
            let mut i = self.inner.lock().unwrap();
            i.reachable.extend(results);
            i.reachable.clone()
        };
        let _ = self.tx.unbounded_send(HubEvent::Reachable(map));
    }
}
