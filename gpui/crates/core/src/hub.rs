//! Keeps a connection to every engine that is turned on: checks whether each is reachable, relays its
//! live events, and starts or restarts it. Updates arrive on the channel returned by [`Hub::new`].

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use bollard::Docker;
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use crate::engine::{EngineConfig, EngineKind, connect};
use crate::model::{EngineEvent, EngineInfo};
use crate::settings::Settings;
use crate::{api, spawn};

/// How often an engine that isn't reachable is looked for.
const POLL: Duration = Duration::from_secs(4);
/// The same for Docker in WSL, where looking runs a program.
const POLL_WSL: Duration = Duration::from_secs(15);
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
    pub fn is_running(&self) -> bool {
        *self == Self::Running
    }

    /// On its way up, so it can't be asked to start again.
    pub fn is_busy(&self) -> bool {
        matches!(self, Self::Connecting | Self::Starting | Self::Restarting)
    }
}

#[derive(Clone, Debug)]
pub enum HubEvent {
    /// An engine's state changed, or it was connected to again.
    Status { engine: String, status: EngineStatus, info: Option<EngineInfo> },
    /// Something changed in an engine: a container started, an image was removed, and so on.
    Engine { engine: String, event: EngineEvent },
}

/// The connection to one engine.
struct Conn {
    config: EngineConfig,
    /// Tells this connection from an earlier one to the same engine, whose work may still be finishing.
    serial: u64,
    docker: Option<Docker>,
    status: EngineStatus,
    /// A start or restart command is running.
    busy: bool,
    starting_since: Option<Instant>,
    /// Start the engine if the first look finds it stopped.
    auto_start: bool,
    poke: Arc<Notify>,
    task: JoinHandle<()>,
}

impl Drop for Conn {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Default)]
struct Inner {
    conns: HashMap<String, Conn>,
    next_serial: u64,
}

#[derive(Clone)]
pub struct Hub {
    inner: Arc<Mutex<Inner>>,
    tx: UnboundedSender<HubEvent>,
}

/// How a look at an engine went.
enum Look {
    /// It was connected until just now.
    Lost,
    Starting,
    Stopped,
}

impl Hub {
    pub fn new(settings: &Settings) -> (Self, UnboundedReceiver<HubEvent>) {
        let (tx, rx) = unbounded();
        let hub = Self { inner: Arc::default(), tx };
        for e in settings.enabled_engines() {
            hub.open(e.clone(), EngineStatus::Connecting, e.start_with_app);
        }
        (hub, rx)
    }

    /// A client for an engine, while it is running.
    pub fn docker(&self, id: &str) -> Option<Docker> {
        self.inner.lock().unwrap().conns.get(id).and_then(|c| c.docker.clone())
    }

    /// Connects to engines that were turned on, lets go of those turned off, and reconnects to those
    /// whose address changed.
    pub fn apply_settings(&self, settings: &Settings) {
        let mut opened = vec![];
        {
            let mut i = self.inner.lock().unwrap();
            i.conns.retain(|id, _| settings.engine(id).is_some_and(|e| e.enabled));
            for e in settings.enabled_engines() {
                match i.conns.get_mut(&e.id) {
                    Some(c) if c.config.same_connection(e) => c.config = e.clone(),
                    _ => opened.push(e.clone()),
                }
            }
        }
        for e in opened {
            let id = e.id.clone();
            let serial = self.open(e, EngineStatus::Connecting, false);
            self.send(&id, serial, EngineStatus::Connecting, None);
        }
    }

    /// Looks at every engine now instead of waiting for the next poll.
    pub fn refresh(&self) {
        for c in self.inner.lock().unwrap().conns.values() {
            c.poke.notify_one();
        }
    }

    pub async fn start(&self, id: &str) -> Result<()> {
        self.run_command(id, false).await
    }

    pub async fn restart(&self, id: &str) -> Result<()> {
        self.run_command(id, true).await
    }

    /// Starts an engine if it isn't running, and waits until it answers.
    pub async fn ensure_running(&self, id: &str) -> Result<Docker> {
        if let Some(d) = self.docker(id) {
            return Ok(d);
        }
        let already = self.inner.lock().unwrap().conns.get(id).is_some_and(|c| matches!(c.status, EngineStatus::Starting | EngineStatus::Restarting));
        if !already {
            self.start(id).await?;
        }
        let deadline = Instant::now() + STARTUP_GRACE;
        while Instant::now() < deadline {
            if let Some(d) = self.docker(id) {
                return Ok(d);
            }
            if let Some(EngineStatus::Error(e)) = self.inner.lock().unwrap().conns.get(id).map(|c| c.status.clone()) {
                bail!("{e}");
            }
            crate::spawn(tokio::time::sleep(Duration::from_millis(400))).await?;
        }
        bail!("It didn't start in time.")
    }

    /// Opens a connection, in place of any earlier one to the same engine.
    fn open(&self, config: EngineConfig, status: EngineStatus, auto_start: bool) -> u64 {
        let mut i = self.inner.lock().unwrap();
        i.next_serial += 1;
        let serial = i.next_serial;
        let poke = Arc::new(Notify::new());
        let (this, id, wake) = (self.clone(), config.id.clone(), poke.clone());
        // The task's first step waits for the lock held here, so it finds the connection in place.
        let task = spawn(async move { this.run_loop(&id, serial, &wake).await });
        let starting_since = (status == EngineStatus::Starting).then(Instant::now);
        i.conns.insert(config.id.clone(), Conn { config, serial, docker: None, status, busy: false, starting_since, auto_start, poke, task });
        serial
    }

    /// Reads or changes a connection, unless it has been closed or replaced.
    fn with<R>(&self, id: &str, serial: u64, f: impl FnOnce(&mut Conn) -> R) -> Option<R> {
        self.inner.lock().unwrap().conns.get_mut(id).filter(|c| c.serial == serial).map(f)
    }

    fn set_status(&self, id: &str, serial: u64, status: EngineStatus, info: Option<EngineInfo>) {
        let changed = self.with(id, serial, |c| {
            let changed = c.status != status || status.is_running();
            c.status = status.clone();
            changed
        });
        if changed == Some(true) {
            self.send(id, serial, status, info);
        }
    }

    fn send(&self, id: &str, serial: u64, status: EngineStatus, info: Option<EngineInfo>) {
        if self.with(id, serial, |_| ()).is_some() {
            let _ = self.tx.unbounded_send(HubEvent::Status { engine: id.to_string(), status, info });
        }
    }

    async fn run_command(&self, id: &str, restart: bool) -> Result<()> {
        let (config, serial) = {
            let mut i = self.inner.lock().unwrap();
            let c = i.conns.get_mut(id).ok_or_else(|| anyhow!("The engine is turned off."))?;
            c.busy = true;
            (c.config.clone(), c.serial)
        };
        self.set_status(id, serial, if restart { EngineStatus::Restarting } else { EngineStatus::Starting }, None);
        let command = config.clone();
        let result = crate::run(async move { if restart { command.restart().await } else { command.start().await } }).await;
        let status = match &result {
            Ok(()) => EngineStatus::Starting,
            Err(e) => EngineStatus::Error(e.to_string()),
        };
        // Turned off or moved to another address in the meantime.
        if self.with(id, serial, |_| ()).is_none() {
            return result;
        }
        if restart {
            // Connect afresh: the old connection can outlive a restart without being of use.
            let serial = self.open(config, status.clone(), false);
            self.send(id, serial, status, None);
        } else {
            self.with(id, serial, |c| {
                c.busy = false;
                c.starting_since = Some(Instant::now());
            });
            // It may have answered before the command returned.
            if !self.with(id, serial, |c| c.status.is_running()).unwrap_or(true) {
                self.set_status(id, serial, status, None);
            }
            self.with(id, serial, |c| c.poke.notify_one());
        }
        result
    }

    async fn run_loop(&self, id: &str, serial: u64, poke: &Notify) {
        loop {
            let Some((config, busy)) = self.with(id, serial, |c| (c.config.clone(), c.busy)) else { return };
            let wait = if busy {
                POLL
            } else {
                match self.look(id, serial, &config).await {
                    Look::Lost => Duration::from_millis(500),
                    Look::Starting => Duration::from_secs(2),
                    Look::Stopped if config.kind == EngineKind::DockerWsl => POLL_WSL,
                    Look::Stopped => POLL,
                }
            };
            let _ = tokio::time::timeout(wait, poke.notified()).await;
        }
    }

    /// Connects if the engine answers, and stays until it goes away; otherwise says why it doesn't.
    async fn look(&self, id: &str, serial: u64, config: &EngineConfig) -> Look {
        let starting = self
            .with(id, serial, |c| matches!(c.status, EngineStatus::Starting | EngineStatus::Restarting) && c.starting_since.is_some_and(|t| t.elapsed() < STARTUP_GRACE))
            .unwrap_or(false);
        let may_run = starting || config.may_be_running().await;
        if may_run {
            let docker = match connect(config) {
                Ok(d) => d,
                Err(e) => {
                    self.set_status(id, serial, EngineStatus::Error(e.to_string()), None);
                    return Look::Stopped;
                }
            };
            if api::ping(&docker).await {
                self.stay(id, serial, docker).await;
                return Look::Lost;
            }
        }
        if self.with(id, serial, |c| c.busy).unwrap_or(true) || starting {
            return Look::Starting;
        }
        if self.with(id, serial, |c| std::mem::take(&mut c.auto_start)).unwrap_or(false) {
            let (this, id) = (self.clone(), id.to_string());
            spawn(async move {
                let _ = this.start(&id).await;
            });
            return Look::Starting;
        }
        let known = self.with(id, serial, |c| matches!(c.status, EngineStatus::Error(_) | EngineStatus::Stopped(_))).unwrap_or(true);
        if !known {
            // Finding out why can boot the WSL distro too, so only when it is up already.
            let why = if may_run { config.diagnose().await } else { None };
            // A start asked for in the meantime has its own say.
            if !self.with(id, serial, |c| c.busy).unwrap_or(true) {
                self.set_status(id, serial, EngineStatus::Stopped(why), None);
            }
        }
        Look::Stopped
    }

    /// Relays a running engine's events until it goes away.
    async fn stay(&self, id: &str, serial: u64, docker: Docker) {
        // Older engines (and Podman) speak an older API version; agree on one both sides know.
        let docker = docker.clone().negotiate_version().await.unwrap_or(docker);
        let info = api::engine_info(&docker).await.ok();
        // Listening starts before the lists are read, so nothing is missed in between.
        let mut events = Box::pin(api::events(&docker));
        self.with(id, serial, |c| {
            c.docker = Some(docker.clone());
            c.auto_start = false;
            c.starting_since = None;
        });
        self.set_status(id, serial, EngineStatus::Running, info);
        while let Some(Ok(event)) = events.next().await {
            let _ = self.tx.unbounded_send(HubEvent::Engine { engine: id.to_string(), event });
        }
        // The next look says how it is.
        self.with(id, serial, |c| c.docker = None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Just enough of an engine: answers pings and versions, and holds the event stream open.
    async fn fake_engine() -> (String, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("tcp://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            let mut open = tokio::task::JoinSet::new();
            loop {
                let Ok((mut socket, _)) = listener.accept().await else { return };
                open.spawn(async move {
                    let mut buffer = vec![0; 4096];
                    while let Ok(n) = socket.read(&mut buffer).await {
                        if n == 0 {
                            return;
                        }
                        let request = String::from_utf8_lossy(&buffer[..n]).into_owned();
                        let path = request.split_whitespace().nth(1).unwrap_or_default();
                        if path.contains("/events") {
                            let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n").await;
                            std::future::pending::<()>().await;
                        }
                        let body = if path.contains("_ping") { "OK" } else { r#"{"Version":"1.2.3","ApiVersion":"1.47","ID":"one"}"# };
                        let kind = if path.contains("_ping") { "text/plain" } else { "application/json" };
                        let reply = format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\r\n{body}", body.len());
                        let _ = socket.write_all(reply.as_bytes()).await;
                    }
                });
            }
        });
        (address, task)
    }

    fn engine(id: &str, endpoint: &str) -> EngineConfig {
        EngineConfig { id: id.into(), name: id.into(), endpoint: endpoint.into(), ..Default::default() }
    }

    /// Waits for an engine to get a status, skipping everything else.
    async fn wait(rx: &mut UnboundedReceiver<HubEvent>, id: &str, want: fn(&EngineStatus) -> bool) -> Option<EngineInfo> {
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                if let Some(HubEvent::Status { engine, status, info }) = rx.next().await
                    && engine == id
                    && want(&status)
                {
                    return info;
                }
            }
        })
        .await
        .expect("the status arrives")
    }

    #[test]
    fn each_engine_is_followed_on_its_own() {
        crate::runtime().block_on(async {
            let (address, server) = fake_engine().await;
            let mut settings = Settings { engines: vec![engine("up", &address), engine("down", "tcp://127.0.0.1:1")], ..Default::default() };
            let (hub, mut rx) = Hub::new(&settings);
            let info = wait(&mut rx, "up", |s| s.is_running()).await.expect("a running engine says what it is");
            assert_eq!((info.version.as_str(), info.daemon_id.as_str()), ("1.2.3", "one"));
            wait(&mut rx, "down", |s| matches!(s, EngineStatus::Stopped(_))).await;
            assert!(hub.docker("up").is_some() && hub.docker("down").is_none());

            // A change that isn't about where the engine is leaves the connection alone.
            settings.engines[0].name = "Renamed".into();
            hub.apply_settings(&settings);
            assert!(hub.docker("up").is_some());

            // Turning one off lets go of it only.
            settings.engines[0].enabled = false;
            settings.engines[1].endpoint = address.clone();
            hub.apply_settings(&settings);
            assert!(hub.docker("up").is_none());
            wait(&mut rx, "down", |s| s.is_running()).await;

            // And an engine that goes away is noticed.
            server.abort();
            wait(&mut rx, "down", |s| matches!(s, EngineStatus::Stopped(_))).await;
            assert!(hub.docker("down").is_none());
        });
    }
}
