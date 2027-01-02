//! What the UI shows: plain, cloneable records mapped from the engine's API.

use std::collections::HashMap;

use chrono::{DateTime, Utc};

pub const LABEL_COMPOSE_PROJECT: &str = "com.docker.compose.project";
pub const LABEL_COMPOSE_SERVICE: &str = "com.docker.compose.service";
pub const LABEL_COMPOSE_WORKDIR: &str = "com.docker.compose.project.working_dir";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ContainerState {
    Created,
    Running,
    Paused,
    Restarting,
    Removing,
    Exited,
    Dead,
    Unknown,
}

impl ContainerState {
    pub fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "created" => Self::Created,
            "running" => Self::Running,
            "paused" => Self::Paused,
            "restarting" => Self::Restarting,
            "removing" => Self::Removing,
            "exited" | "stopped" => Self::Exited,
            "dead" => Self::Dead,
            _ => Self::Unknown,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Created => "Created",
            Self::Running => "Running",
            Self::Paused => "Paused",
            Self::Restarting => "Restarting",
            Self::Removing => "Removing",
            Self::Exited => "Exited",
            Self::Dead => "Dead",
            Self::Unknown => "Unknown",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Port {
    pub host_ip: Option<String>,
    pub private: u16,
    pub public: Option<u16>,
    pub protocol: String,
}

impl Port {
    /// "1434 → 1433", or "2375/tcp" when not published.
    pub fn label(&self) -> String {
        match self.public {
            Some(p) if self.protocol == "tcp" => format!("{p} → {}", self.private),
            Some(p) => format!("{p} → {}/{}", self.private, self.protocol),
            None => format!("{}/{}", self.private, self.protocol),
        }
    }
}

/// Collapses IPv4 and IPv6 bindings of the same port into one.
pub fn dedupe_ports(mut ports: Vec<Port>) -> Vec<Port> {
    ports.sort_by_key(|p| (p.public.is_none(), p.public, p.private));
    ports.dedup_by(|a, b| a.private == b.private && a.public == b.public && a.protocol == b.protocol);
    ports
}

pub fn ports_label(ports: &[Port]) -> String {
    let published: Vec<&Port> = ports.iter().filter(|p| p.public.is_some()).collect();
    let shown: Vec<&Port> = if published.is_empty() { ports.iter().collect() } else { published };
    match shown.len() {
        0 => "—".into(),
        1 | 2 => shown.iter().map(|p| p.label()).collect::<Vec<_>>().join(", "),
        n => format!("{}, +{}", shown[0].label(), n - 1),
    }
}

/// One thing on one engine. IDs and names are only unique within an engine: two engines can each have
/// a volume called "data".
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    /// The engine, by its ID in the settings.
    pub engine: String,
    /// A container, image or network ID, or a volume's name.
    pub id: String,
}

impl Key {
    pub fn new(engine: impl Into<String>, id: impl Into<String>) -> Self {
        Self { engine: engine.into(), id: id.into() }
    }
}

#[derive(Clone, Debug)]
pub struct Container {
    /// The engine it's on, by its ID in the settings.
    pub engine: String,
    pub id: String,
    pub name: String,
    pub image: String,
    pub image_id: String,
    pub state: ContainerState,
    /// The engine's own wording, such as "Up 4 hours" or "Exited (255) 25 hours ago".
    pub status: String,
    pub created: Option<DateTime<Utc>>,
    pub ports: Vec<Port>,
    pub labels: HashMap<String, String>,
    /// Names of the volumes it mounts.
    pub volumes: Vec<String>,
}

impl Container {
    pub fn key(&self) -> Key {
        Key::new(&self.engine, &self.id)
    }
    /// Stopped by itself with an error. Being told to stop (SIGINT, SIGKILL or SIGTERM) isn't one:
    /// that's how many images end after `docker stop`.
    pub fn failed(&self) -> bool {
        match self.state {
            ContainerState::Dead => true,
            ContainerState::Exited => !matches!(self.exit_code(), None | Some(0 | 130 | 137 | 143)),
            _ => false,
        }
    }
    pub fn short_id(&self) -> &str {
        &self.id[..self.id.len().min(12)]
    }
    pub fn is_running(&self) -> bool {
        self.state == ContainerState::Running
    }
    pub fn compose_project(&self) -> Option<&str> {
        self.labels.get(LABEL_COMPOSE_PROJECT).map(String::as_str)
    }
    pub fn compose_service(&self) -> Option<&str> {
        self.labels.get(LABEL_COMPOSE_SERVICE).map(String::as_str)
    }
    /// The exit code in "Exited (255) 25 hours ago".
    pub fn exit_code(&self) -> Option<i64> {
        let s = self.status.find('(')?;
        let e = self.status[s..].find(')')? + s;
        self.status[s + 1..e].trim().parse().ok()
    }
    /// "Exited (255)" for the status chip.
    pub fn state_label(&self) -> String {
        match (self.state, self.exit_code()) {
            (ContainerState::Exited, Some(code)) => format!("Exited ({code})"),
            (s, _) => s.label().into(),
        }
    }
    /// "Up 4 hours" or "25 hours ago": the status without the state word.
    pub fn since(&self) -> String {
        let s = self.status.trim();
        if self.state == ContainerState::Created {
            return String::new();
        }
        if let Some(rest) = s.strip_prefix("Exited") {
            return rest.split_once(')').map(|(_, r)| r.trim()).unwrap_or(rest.trim()).into();
        }
        s.into()
    }
}

#[derive(Clone, Debug)]
pub struct Mount {
    pub kind: String,
    pub name: Option<String>,
    pub source: String,
    pub destination: String,
    pub read_write: bool,
}

#[derive(Clone, Debug)]
pub struct NetworkAttachment {
    pub network: String,
    pub ip: Option<String>,
    pub mac: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ContainerDetails {
    pub id: String,
    pub name: String,
    pub image: String,
    pub state: ContainerState,
    pub exit_code: Option<i64>,
    pub error: Option<String>,
    pub tty: bool,
    pub command: Option<String>,
    pub entrypoint: Option<String>,
    pub working_dir: Option<String>,
    pub created: Option<DateTime<Utc>>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub restart_policy: Option<String>,
    pub health: Option<String>,
    pub hostname: Option<String>,
    pub platform: Option<String>,
    pub env: Vec<(String, String)>,
    pub mounts: Vec<Mount>,
    pub networks: Vec<NetworkAttachment>,
    pub ports: Vec<Port>,
    pub labels: HashMap<String, String>,
    pub raw_json: String,
}

impl ContainerDetails {
    pub fn short_id(&self) -> &str {
        &self.id[..self.id.len().min(12)]
    }
    pub fn compose_project(&self) -> Option<&str> {
        self.labels.get(LABEL_COMPOSE_PROJECT).map(String::as_str)
    }
    pub fn compose_service(&self) -> Option<&str> {
        self.labels.get(LABEL_COMPOSE_SERVICE).map(String::as_str)
    }
}

#[derive(Clone, Debug)]
pub struct Image {
    /// The engine it's on, by its ID in the settings.
    pub engine: String,
    pub id: String,
    pub repository: String,
    pub tag: String,
    pub size: i64,
    pub created: Option<DateTime<Utc>>,
    pub containers: i64,
}

impl Image {
    pub fn key(&self) -> Key {
        Key::new(&self.engine, &self.id)
    }
    pub fn short_id(&self) -> String {
        let s = self.id.strip_prefix("sha256:").unwrap_or(&self.id);
        s[..s.len().min(12)].into()
    }
    pub fn is_dangling(&self) -> bool {
        self.repository == "<none>"
    }
    /// What to pass to the engine to use this image: "repo:tag", or the short ID when untagged.
    pub fn reference(&self) -> String {
        if self.is_dangling() { self.short_id() } else { format!("{}:{}", self.repository, self.tag) }
    }
}

#[derive(Clone, Debug)]
pub struct ImageDetails {
    pub id: String,
    pub entrypoint: Option<String>,
    pub command: Option<String>,
    pub exposed_ports: Vec<String>,
    pub platform: String,
    pub env: Vec<(String, String)>,
    pub working_dir: Option<String>,
    pub created: Option<DateTime<Utc>>,
    pub size: i64,
}

#[derive(Clone, Debug)]
pub struct Volume {
    /// The engine it's on, by its ID in the settings.
    pub engine: String,
    pub name: String,
    pub driver: String,
    pub mountpoint: String,
    pub created: Option<DateTime<Utc>>,
    pub labels: HashMap<String, String>,
    pub size: Option<i64>,
}

impl Volume {
    pub fn key(&self) -> Key {
        Key::new(&self.engine, &self.name)
    }
    /// Anonymous volumes get a 64-character hex name.
    pub fn is_anonymous(&self) -> bool {
        self.name.len() == 64 && self.name.chars().all(|c| c.is_ascii_hexdigit())
    }
}

#[derive(Clone, Debug)]
pub struct NetworkMember {
    pub id: String,
    pub name: String,
    pub ipv4: Option<String>,
    pub mac: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Network {
    /// The engine it's on, by its ID in the settings.
    pub engine: String,
    pub id: String,
    pub name: String,
    pub driver: String,
    pub scope: String,
    pub subnet: Option<String>,
    pub gateway: Option<String>,
    pub internal: bool,
    pub ipv6: bool,
    pub created: Option<DateTime<Utc>>,
    pub labels: HashMap<String, String>,
    pub members: Vec<NetworkMember>,
}

impl Network {
    pub fn key(&self) -> Key {
        Key::new(&self.engine, &self.id)
    }
    pub fn is_built_in(&self) -> bool {
        matches!(self.name.as_str(), "bridge" | "host" | "none" | "podman")
    }
    pub fn short_id(&self) -> &str {
        &self.id[..self.id.len().min(12)]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FileEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: i64,
    /// Unix seconds.
    pub modified: Option<i64>,
    pub mode: String,
    pub owner: String,
}

#[derive(Clone, Debug)]
pub struct LogLine {
    pub timestamp: Option<DateTime<Utc>>,
    pub stderr: bool,
    pub text: String,
}

#[derive(Clone, Debug, Default)]
pub struct EngineInfo {
    /// The same for every way of reaching one Docker, such as Docker Desktop and its WSL integration.
    pub daemon_id: String,
    pub version: String,
    pub api_version: String,
    pub os: String,
    pub arch: String,
    pub cpus: i64,
    pub memory: i64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Usage {
    pub cpu_percent: f64,
    pub memory: u64,
    pub memory_limit: u64,
}

#[derive(Clone, Debug)]
pub struct EngineEvent {
    pub kind: String,
    pub action: String,
    pub id: String,
    pub attributes: HashMap<String, String>,
}

impl EngineEvent {
    pub fn name(&self) -> Option<&str> {
        self.attributes.get("name").map(String::as_str)
    }
}

// ---- Run a container ----

#[derive(Clone, Debug, Default)]
pub struct PortBinding {
    pub host: String,
    pub container: String,
    pub udp: bool,
}

#[derive(Clone, Debug, Default)]
pub struct VolumeBinding {
    /// A volume name, or a folder on this computer.
    pub source: String,
    pub target: String,
    pub read_only: bool,
}

impl VolumeBinding {
    pub fn is_host_folder(&self) -> bool {
        let s = self.source.trim();
        s.starts_with('/') || s.starts_with('.') || s.starts_with('~') || (s.len() > 1 && s.as_bytes()[1] == b':')
    }
}

#[derive(Clone, Debug, Default)]
pub struct RunRequest {
    pub image: String,
    pub name: String,
    pub ports: Vec<PortBinding>,
    pub volumes: Vec<VolumeBinding>,
    pub env: Vec<(String, String)>,
    pub network: String,
    pub restart: String,
    pub command: String,
    pub auto_remove: bool,
    pub start: bool,
}

impl RunRequest {
    /// The `docker run` command that does the same thing, for people who want to copy it.
    pub fn preview(&self, cli: &str) -> String {
        use crate::util::{join_command, quote, split_command};
        let mut parts = vec![format!("{cli} run -d")];
        if !self.name.trim().is_empty() {
            parts.push(format!("--name {}", quote(self.name.trim())));
        }
        for p in self.ports.iter().filter(|p| !p.container.trim().is_empty()) {
            let host = if p.host.trim().is_empty() { String::new() } else { format!("{}:", p.host.trim()) };
            parts.push(format!("-p {host}{}{}", p.container.trim(), if p.udp { "/udp" } else { "" }));
        }
        for v in self.volumes.iter().filter(|v| !v.source.trim().is_empty() || !v.target.trim().is_empty()) {
            let ro = if v.read_only { ":ro" } else { "" };
            parts.push(format!("-v {}", quote(&format!("{}:{}{ro}", v.source.trim(), v.target.trim()))));
        }
        for (k, v) in self.env.iter().filter(|(k, _)| !k.trim().is_empty()) {
            parts.push(format!("-e {}", quote(&format!("{}={v}", k.trim()))));
        }
        if !self.network.trim().is_empty() {
            parts.push(format!("--network {}", quote(self.network.trim())));
        }
        if self.auto_remove {
            parts.push("--rm".into());
        } else if !self.restart.is_empty() && self.restart != "no" {
            parts.push(format!("--restart {}", self.restart));
        }
        parts.push(if self.image.trim().is_empty() { "<image>".into() } else { self.image.trim().into() });
        let cmd = split_command(&self.command);
        if !cmd.is_empty() {
            parts.push(join_command(&cmd));
        }
        parts.join(" \\\n  ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn being_told_to_stop_is_not_an_error() {
        assert!(c(ContainerState::Exited, "Exited (1) 2 hours ago").failed());
        for told in ["Exited (0) 2 hours ago", "Exited (137) 2 hours ago", "Exited (143) 2 hours ago"] {
            assert!(!c(ContainerState::Exited, told).failed(), "{told}");
        }
        assert!(!c(ContainerState::Running, "Up 2 hours").failed());
    }

    fn c(state: ContainerState, status: &str) -> Container {
        Container {
            engine: "e".into(),
            id: "0123456789abcdef".into(),
            name: "x".into(),
            image: "i".into(),
            image_id: "".into(),
            state,
            status: status.into(),
            created: None,
            ports: vec![],
            labels: HashMap::new(),
            volumes: vec![],
        }
    }

    #[test]
    fn container_status_words() {
        let e = c(ContainerState::Exited, "Exited (255) 25 hours ago");
        assert_eq!(e.exit_code(), Some(255));
        assert_eq!(e.state_label(), "Exited (255)");
        assert_eq!(e.since(), "25 hours ago");
        assert_eq!(c(ContainerState::Running, "Up 4 hours").since(), "Up 4 hours");
        assert_eq!(e.short_id(), "0123456789ab");
    }

    #[test]
    fn port_labels() {
        let ports = dedupe_ports(vec![
            Port { host_ip: Some("0.0.0.0".into()), private: 1433, public: Some(1434), protocol: "tcp".into() },
            Port { host_ip: Some("::".into()), private: 1433, public: Some(1434), protocol: "tcp".into() },
        ]);
        assert_eq!(ports_label(&ports), "1434 → 1433");
        assert_eq!(ports_label(&[]), "—");
    }

    #[test]
    fn run_preview() {
        let r = RunRequest {
            image: "postgres:16".into(),
            name: "db".into(),
            ports: vec![PortBinding { host: "5432".into(), container: "5432".into(), udp: false }],
            env: vec![("POSTGRES_PASSWORD".into(), "a b".into())],
            restart: "unless-stopped".into(),
            ..Default::default()
        };
        assert_eq!(
            r.preview("docker"),
            "docker run -d \\\n  --name db \\\n  -p 5432:5432 \\\n  -e 'POSTGRES_PASSWORD=a b' \\\n  --restart unless-stopped \\\n  postgres:16"
        );
    }
}
