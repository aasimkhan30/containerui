//! The container engines ContainerUI can talk to, how to reach each one, and how to start it.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use bollard::{API_DEFAULT_VERSION, Docker};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EngineKind {
    DockerDesktop,
    Podman,
    /// Docker Engine installed inside a WSL distro (Windows only).
    DockerWsl,
    /// Docker Engine running directly on this machine (Linux).
    Docker,
    Colima,
    OrbStack,
    /// Apple's `container` (macOS on Apple silicon), reached through socktainer's Docker-compatible API.
    AppleContainer,
}

impl EngineKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::DockerDesktop => "Docker Desktop",
            Self::Podman => "Podman",
            Self::DockerWsl => "Docker in WSL",
            Self::Docker => "Docker",
            Self::Colima => "Colima",
            Self::OrbStack => "OrbStack",
            Self::AppleContainer => "Apple container",
        }
    }

    /// The CLI shown in command previews.
    pub fn cli(self) -> &'static str {
        match self {
            Self::Podman => "podman",
            Self::AppleContainer => "container",
            _ => "docker",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EngineConfig {
    pub id: String,
    pub kind: EngineKind,
    pub name: String,
    pub enabled: bool,
    /// `npipe:////./pipe/docker_engine`, `unix:///var/run/docker.sock`, or for Docker in WSL the socket path inside the distro.
    pub endpoint: String,
    /// The Podman machine, Colima profile or WSL distro.
    pub machine: String,
    /// Where the engine's CLI lives, when it isn't on PATH.
    pub cli_path: String,
    /// Start it when ContainerUI opens, if it isn't running.
    pub start_with_app: bool,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            kind: EngineKind::Docker,
            name: String::new(),
            enabled: true,
            endpoint: String::new(),
            machine: String::new(),
            cli_path: String::new(),
            start_with_app: false,
        }
    }
}

fn home() -> String {
    dirs::home_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

fn cfg(kind: EngineKind, endpoint: String, machine: &str) -> EngineConfig {
    let id = match kind {
        EngineKind::DockerDesktop => "docker-desktop",
        EngineKind::Podman => "podman",
        EngineKind::DockerWsl => "docker-wsl",
        EngineKind::Docker => "docker",
        EngineKind::Colima => "colima",
        EngineKind::OrbStack => "orbstack",
        EngineKind::AppleContainer => "apple-container",
    };
    EngineConfig { id: id.into(), kind, name: kind.label().into(), enabled: true, endpoint, machine: machine.into(), cli_path: String::new(), start_with_app: false }
}

/// The engines worth offering on this operating system.
pub fn default_engines() -> Vec<EngineConfig> {
    let h = home();
    if cfg!(windows) {
        vec![
            cfg(EngineKind::DockerWsl, "/var/run/docker.sock".into(), "Ubuntu"),
            cfg(EngineKind::DockerDesktop, "npipe:////./pipe/docker_engine".into(), ""),
            cfg(EngineKind::Podman, "npipe:////./pipe/podman-machine-default".into(), "podman-machine-default"),
        ]
    } else if cfg!(target_os = "macos") {
        let mut list = vec![
            cfg(EngineKind::DockerDesktop, format!("unix://{h}/.docker/run/docker.sock"), ""),
            cfg(EngineKind::OrbStack, format!("unix://{h}/.orbstack/run/docker.sock"), ""),
            cfg(EngineKind::Colima, format!("unix://{h}/.colima/default/docker.sock"), "default"),
            cfg(
                EngineKind::Podman,
                format!("unix://{h}/.local/share/containers/podman/machine/podman.sock"),
                "podman-machine-default",
            ),
        ];
        // Apple's container runs only on Apple silicon.
        if cfg!(target_arch = "aarch64") {
            list.push(cfg(EngineKind::AppleContainer, format!("unix://{h}/.socktainer/container.sock"), ""));
        }
        list
    } else {
        let runtime_dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/run/user/1000".into());
        vec![
            cfg(EngineKind::Docker, "unix:///var/run/docker.sock".into(), ""),
            cfg(EngineKind::Podman, format!("unix://{runtime_dir}/podman/podman.sock"), ""),
            cfg(EngineKind::DockerDesktop, format!("unix://{h}/.docker/desktop/docker.sock"), ""),
        ]
    }
}

const TIMEOUT_SECS: u64 = 120;

/// Opens a client for an engine. Nothing is sent until the first call.
pub fn connect(config: &EngineConfig) -> Result<Docker> {
    let endpoint = config.endpoint.trim();
    let docker = match config.kind {
        #[cfg(windows)]
        EngineKind::DockerWsl => crate::wsl::connect(config.machine.trim(), endpoint, TIMEOUT_SECS)?,
        #[cfg(windows)]
        _ if endpoint.starts_with("npipe://") || endpoint.starts_with(r"\\.\pipe\") => {
            Docker::connect_with_named_pipe(endpoint, TIMEOUT_SECS, API_DEFAULT_VERSION)?
        }
        _ if endpoint.starts_with("tcp://") || endpoint.starts_with("http://") => {
            Docker::connect_with_http(&endpoint.replacen("tcp://", "http://", 1), TIMEOUT_SECS, API_DEFAULT_VERSION)?
        }
        #[cfg(unix)]
        _ => Docker::connect_with_unix(endpoint, TIMEOUT_SECS, API_DEFAULT_VERSION)?,
        #[cfg(not(unix))]
        _ => bail!("{} isn't an endpoint ContainerUI can reach on this computer.", endpoint),
    };
    Ok(docker)
}

/// A command that doesn't flash a console window on Windows.
pub fn hidden_command(program: impl AsRef<std::ffi::OsStr>) -> tokio::process::Command {
    #[allow(unused_mut)]
    let mut cmd = tokio::process::Command::new(program);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Looks for a command-line tool on PATH and, on macOS, where Homebrew and the engines' own
/// installers put them: an app opened from the Finder gets a PATH without those folders.
pub fn find_tool(name: &str) -> Option<PathBuf> {
    if let Some(p) = find_on_path(name) {
        return Some(p);
    }
    if !cfg!(target_os = "macos") {
        return None;
    }
    let h = home();
    ["/opt/homebrew/bin".to_string(), "/usr/local/bin".into(), format!("{h}/.orbstack/bin"), format!("{h}/.local/bin")]
        .into_iter()
        .map(|dir| Path::new(&dir).join(name))
        .find(|p| p.is_file())
}

/// [`find_tool`], or an error that says what to install.
fn require_tool(name: &str, install: &str) -> Result<PathBuf> {
    find_tool(name).ok_or_else(|| anyhow!("{name} wasn't found. {install}"))
}

/// Looks for an executable on PATH.
pub fn find_on_path(name: &str) -> Option<PathBuf> {
    let exts: Vec<String> = if cfg!(windows) { vec![".exe".into(), String::new()] } else { vec![String::new()] };
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).find_map(|dir| {
        exts.iter().map(|e| dir.join(format!("{name}{e}"))).find(|p| p.is_file())
    })
}

fn first_existing(candidates: &[Option<PathBuf>]) -> Option<PathBuf> {
    candidates.iter().flatten().find(|p| p.is_file()).cloned()
}

impl EngineConfig {
    /// Whether both reach the same engine the same way, so a connection can be kept.
    pub fn same_connection(&self, other: &Self) -> bool {
        (self.kind, self.endpoint.trim(), self.machine.trim()) == (other.kind, other.endpoint.trim(), other.machine.trim())
    }

    /// False when it can't be running, found out without starting anything: connecting to Docker in
    /// WSL would boot a stopped distro just to see whether Docker runs in it.
    pub async fn may_be_running(&self) -> bool {
        if self.kind != EngineKind::DockerWsl {
            return true;
        }
        match run("wsl.exe", &["--list", "--running", "--quiet"], 15).await {
            Ok(out) => lists_distro(&out.stdout, &self.machine),
            Err(_) => true,
        }
    }

    fn configured_cli(&self) -> Option<PathBuf> {
        let p = self.cli_path.trim();
        (!p.is_empty()).then(|| PathBuf::from(p))
    }

    /// The docker or podman executable for this engine, if one can be found.
    pub fn find_cli(&self) -> Option<PathBuf> {
        let name = self.kind.cli();
        let mut candidates = vec![self.configured_cli(), find_on_path(name)];
        if cfg!(windows) {
            let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
            candidates.push(Some(match self.kind {
                EngineKind::Podman => Path::new(&pf).join(r"RedHat\Podman\podman.exe"),
                _ => Path::new(&pf).join(r"Docker\Docker\resources\bin\docker.exe"),
            }));
        } else if cfg!(target_os = "macos") {
            for dir in ["/opt/podman/bin", "/Applications/Docker.app/Contents/Resources/bin"] {
                candidates.push(Some(Path::new(dir).join(name)));
            }
            candidates.push(find_tool(name));
        }
        first_existing(&candidates)
    }

    pub fn summary(&self) -> String {
        match self.kind {
            EngineKind::DockerWsl => format!("{} · {}", self.machine, self.endpoint),
            EngineKind::Podman if !self.machine.is_empty() => format!("{} · {}", self.machine, self.endpoint),
            _ => self.endpoint.clone(),
        }
    }

    /// Starts the engine, or asks the OS to.
    pub async fn start(&self) -> Result<()> {
        match self.kind {
            EngineKind::DockerWsl => {
                self.wsl_root("service docker start 2>/dev/null || systemctl start docker", 120).await
            }
            EngineKind::Podman if cfg!(target_os = "linux") => {
                run_ok("systemctl", &["--user", "start", "podman.socket"], 60).await
            }
            EngineKind::Podman => {
                let cli = self.require_cli()?;
                run_ok(&cli, &["machine", "start", &self.machine], 300).await
            }
            EngineKind::Colima => {
                let colima = require_tool("colima", "Install it with: brew install colima")?;
                run_ok(&colima, &["start", "--profile", self.machine_or("default")], 300).await
            }
            EngineKind::OrbStack => match find_tool("orb") {
                Some(orb) => run_ok(&orb, &["start"], 120).await,
                None => open_app("OrbStack"),
            },
            EngineKind::AppleContainer => self.start_apple_container().await,
            EngineKind::Docker => run_ok("pkexec", &["systemctl", "start", "docker"], 120).await,
            EngineKind::DockerDesktop => {
                let cli = self.require_cli();
                match cli {
                    Ok(cli) if run_ok(&cli, &["desktop", "start", "--detach"], 60).await.is_ok() => Ok(()),
                    _ => open_docker_desktop(),
                }
            }
        }
    }

    pub async fn restart(&self) -> Result<()> {
        match self.kind {
            EngineKind::DockerWsl => {
                self.wsl_root("service docker restart 2>/dev/null || systemctl restart docker", 120).await
            }
            EngineKind::Podman if cfg!(target_os = "linux") => {
                run_ok("systemctl", &["--user", "restart", "podman.socket"], 60).await
            }
            EngineKind::Podman => {
                let cli = self.require_cli()?;
                let stop = run(&cli, &["machine", "stop", &self.machine], 180).await?;
                if !stop.ok && !stop.message().to_lowercase().contains("not running") {
                    bail!("{}", stop.message());
                }
                run_ok(&cli, &["machine", "start", &self.machine], 300).await
            }
            EngineKind::Colima => {
                let colima = require_tool("colima", "Install it with: brew install colima")?;
                run_ok(&colima, &["restart", "--profile", self.machine_or("default")], 300).await
            }
            EngineKind::OrbStack => {
                let orb = require_tool("orb", "Open OrbStack once so it installs its command-line tools.")?;
                run_ok(&orb, &["restart"], 120).await
            }
            EngineKind::AppleContainer => {
                let container = self.require_cli()?;
                // socktainer goes with the services it talks to.
                let _ = run("pkill", &["-x", "socktainer"], 10).await;
                run_ok(&container, &["system", "stop"], 120).await?;
                self.start_apple_container().await
            }
            EngineKind::Docker => run_ok("pkexec", &["systemctl", "restart", "docker"], 120).await,
            EngineKind::DockerDesktop => {
                let cli = self.require_cli()?;
                run_ok(&cli, &["desktop", "restart", "--detach"], 60).await
            }
        }
    }

    /// Explains why the engine can't be reached, when there is something specific to say.
    pub async fn diagnose(&self) -> Option<String> {
        match self.kind {
            EngineKind::DockerWsl => {
                let socket = self.endpoint.replace('\'', "");
                let script = format!("command -v socat >/dev/null 2>&1 || echo NOSOCAT; [ -S '{socket}' ] || echo NOSOCKET");
                let r = match run("wsl.exe", &["-d", &self.machine, "-u", "root", "--", "sh", "-c", &script], 30).await {
                    Ok(r) => r,
                    Err(_) => return Some("WSL didn't respond. Check that WSL is installed and working.".into()),
                };
                if r.stdout.contains("NOSOCAT") {
                    Some(format!(
                        "socat isn't installed in {}. ContainerUI uses it to reach Docker. Install it with: sudo apt install socat",
                        self.machine
                    ))
                } else if r.stdout.contains("NOSOCKET") {
                    Some(format!("Docker isn't running in {} ({} wasn't found).", self.machine, self.endpoint))
                } else if !r.ok {
                    Some(format!("The WSL distro \"{}\" couldn't be started. Check its name on the Engines page.", self.machine))
                } else {
                    None
                }
            }
            EngineKind::AppleContainer if self.find_cli().is_none() => {
                Some("Apple's container tool wasn't found. Install it from github.com/apple/container (macOS 26 on Apple silicon).".into())
            }
            EngineKind::AppleContainer if find_tool("socktainer").is_none() => Some(
                "ContainerUI reaches Apple container through socktainer, which isn't installed. Install it with: brew install socktainer".into(),
            ),
            EngineKind::Podman if !cfg!(target_os = "linux") && self.find_cli().is_none() => {
                Some("podman wasn't found, so ContainerUI can't start or restart Podman. Set its location on the Engines page.".into())
            }
            _ => None,
        }
    }

    /// Starts Apple's container services, then socktainer, which serves the Docker API on their behalf.
    async fn start_apple_container(&self) -> Result<()> {
        let container = self.require_cli()?;
        let socktainer = require_tool("socktainer", "ContainerUI reaches Apple container through it. Install it with: brew install socktainer")?;
        run_ok(&container, &["system", "start"], 180).await?;
        let socket = self.endpoint.trim().trim_start_matches("unix://").to_string();
        if !Path::new(&socket).exists() {
            // A daemon: it keeps running after ContainerUI quits, like the engines' own background services.
            std::process::Command::new(socktainer)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .context("Couldn't start socktainer.")?;
        }
        Ok(())
    }

    fn machine_or<'a>(&'a self, fallback: &'a str) -> &'a str {
        if self.machine.trim().is_empty() { fallback } else { self.machine.trim() }
    }

    fn require_cli(&self) -> Result<PathBuf> {
        self.find_cli().ok_or_else(|| anyhow!("{} wasn't found. Set its location on the Engines page.", self.kind.cli()))
    }

    async fn wsl_root(&self, script: &str, timeout: u64) -> Result<()> {
        run_ok("wsl.exe", &["-d", &self.machine, "-u", "root", "--", "sh", "-c", script], timeout).await
    }

    /// The program and arguments that open an interactive shell in a container.
    pub fn exec_command(&self, container_id: &str, shells: &[String]) -> Result<(String, Vec<String>)> {
        let script = crate::util::try_shells_script(shells);
        let exec = vec!["exec".to_string(), "-it".into(), container_id.into(), "sh".into(), "-c".into(), script];
        match self.kind {
            EngineKind::DockerWsl => {
                let mut args: Vec<String> = ["-d", &self.machine, "-u", "root", "--", "docker"].iter().map(|s| s.to_string()).collect();
                args.extend(exec);
                Ok(("wsl.exe".into(), args))
            }
            _ => {
                let cli = self.require_cli()?;
                // podman uses its default machine connection; docker is pointed at this engine's endpoint.
                // `container` talks to Apple's own services, not the socket.
                let mut args = if matches!(self.kind, EngineKind::Podman | EngineKind::AppleContainer) { vec![] } else { vec!["-H".to_string(), self.endpoint.clone()] };
                args.extend(exec);
                Ok((cli.to_string_lossy().into_owned(), args))
            }
        }
    }

    /// Opens a terminal window with a shell inside the container.
    pub fn open_terminal(&self, container_id: &str, shells: &[String], title: &str) -> Result<()> {
        let (program, args) = self.exec_command(container_id, shells)?;
        open_in_terminal(&program, &args, title)
    }

    /// How the engine sees a folder on this computer when it is mounted into a container.
    pub fn host_path_for_engine(&self, path: &str) -> String {
        match self.kind {
            EngineKind::DockerWsl | EngineKind::Podman if cfg!(windows) => crate::util::windows_to_wsl(path),
            _ => path.into(),
        }
    }
}

/// Whether `wsl --list --quiet` names a distro. It writes UTF-16, which leaves a zero after each letter.
fn lists_distro(stdout: &str, distro: &str) -> bool {
    stdout.replace(['\0', '\u{feff}'], "").lines().any(|l| l.trim().eq_ignore_ascii_case(distro.trim()))
}

/// Opens a macOS app by name.
fn open_app(name: &str) -> Result<()> {
    std::process::Command::new("open").args(["-a", name]).spawn().with_context(|| format!("{name} isn't installed."))?;
    Ok(())
}

fn open_docker_desktop() -> Result<()> {
    if cfg!(windows) {
        let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
        let exe = Path::new(&pf).join(r"Docker\Docker\Docker Desktop.exe");
        std::process::Command::new(exe).spawn().context("Docker Desktop isn't installed.")?;
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open").args(["-a", "Docker"]).spawn()?;
    } else {
        std::process::Command::new("systemctl").args(["--user", "start", "docker-desktop"]).spawn()?;
    }
    Ok(())
}

pub struct RunOutput {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

impl RunOutput {
    pub fn message(&self) -> String {
        let m = if self.stderr.trim().is_empty() { &self.stdout } else { &self.stderr };
        m.replace('\0', "").trim().to_string()
    }
}

pub async fn run(program: impl AsRef<std::ffi::OsStr>, args: &[&str], timeout_secs: u64) -> Result<RunOutput> {
    let name = program.as_ref().to_string_lossy().into_owned();
    let mut cmd = hidden_command(program);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let child = cmd.spawn().with_context(|| format!("Couldn't run {name}."))?;
    let out = tokio::time::timeout(Duration::from_secs(timeout_secs), child.wait_with_output())
        .await
        .map_err(|_| anyhow!("{name} took too long."))??;
    Ok(RunOutput {
        ok: out.status.success(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    })
}

async fn run_ok(program: impl AsRef<std::ffi::OsStr>, args: &[&str], timeout_secs: u64) -> Result<()> {
    let name = Path::new(program.as_ref()).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let r = run(program, args, timeout_secs).await?;
    if r.ok {
        Ok(())
    } else {
        let m = r.message();
        bail!("{}", if m.is_empty() { format!("{name} failed.") } else { m })
    }
}

/// Opens a new terminal window running a program.
pub fn open_in_terminal(program: &str, args: &[String], title: &str) -> Result<()> {
    #[cfg(windows)]
    {
        if let Some(wt) = find_on_path("wt") {
            std::process::Command::new(wt).args(["new-tab", "--title", title, "--"]).arg(program).args(args).spawn()?;
        } else {
            std::process::Command::new("cmd").args(["/c", "start", title, program]).args(args).spawn()?;
        }
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        let line = std::iter::once(program.to_string()).chain(args.iter().cloned()).collect::<Vec<_>>();
        let shell = crate::util::join_command(&line).replace('\\', "\\\\").replace('"', "\\\"");
        let script = format!("tell application \"Terminal\"\nactivate\ndo script \"{shell}\"\nend tell");
        let _ = title;
        std::process::Command::new("osascript").args(["-e", &script]).spawn()?;
        return Ok(());
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let terminals: [(&str, &[&str]); 6] = [
            ("x-terminal-emulator", &["-e"]),
            ("gnome-terminal", &["--"]),
            ("konsole", &["-e"]),
            ("xfce4-terminal", &["-x"]),
            ("alacritty", &["-e"]),
            ("xterm", &["-e"]),
        ];
        let _ = title;
        for (term, flag) in terminals {
            if let Some(path) = find_on_path(term) {
                std::process::Command::new(path).args(flag).arg(program).args(args).spawn()?;
                return Ok(());
            }
        }
        bail!("No terminal app was found.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_distros_are_read_from_utf16() {
        let out = "U\0b\0u\0n\0t\0u\0\r\0\n\0d\0o\0c\0k\0e\0r\0-\0d\0e\0s\0k\0t\0o\0p\0\r\0\n\0";
        assert!(lists_distro(out, "ubuntu"));
        assert!(!lists_distro(out, "Ubuntu-24.04"));
        assert!(!lists_distro("There are no running distributions.", "Ubuntu"));
    }

    #[test]
    fn a_new_name_keeps_the_connection() {
        let a = EngineConfig { endpoint: "tcp://a".into(), ..Default::default() };
        assert!(a.same_connection(&EngineConfig { name: "Work".into(), start_with_app: true, ..a.clone() }));
        assert!(!a.same_connection(&EngineConfig { endpoint: "tcp://b".into(), ..a.clone() }));
    }
}
