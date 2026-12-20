//! App settings, saved as JSON in the user's config folder.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::engine::{EngineConfig, EngineKind, default_engines};

/// Light or dark colours, or whichever the system uses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub engines: Vec<EngineConfig>,
    /// The engine selected when the app starts.
    pub default_engine: String,
    /// Start the default engine when the app opens and it isn't running.
    pub start_engine: bool,
    pub launch_at_login: bool,
    /// Keep running in the tray when the window is closed, where there is a tray icon.
    pub close_to_tray: bool,
    /// Shells to try, in order, when opening a terminal in a container.
    pub shells: String,
    pub show_timestamps: bool,
    /// Ask before deleting or stopping things.
    pub confirm_destructive: bool,
    pub notify_on_exit: bool,
    /// Width of the explorer next to the activity rail, in pixels.
    pub explorer_width: f32,
    /// Whether the explorer is shown next to the activity rail.
    pub show_explorer: bool,
    pub appearance: Appearance,
}

impl Default for Settings {
    fn default() -> Self {
        let engines = default_engines();
        Self {
            default_engine: engines.first().map(|e| e.id.clone()).unwrap_or_default(),
            engines,
            start_engine: true,
            launch_at_login: false,
            close_to_tray: true,
            shells: "bash, sh".into(),
            show_timestamps: true,
            confirm_destructive: true,
            notify_on_exit: true,
            explorer_width: 240.,
            show_explorer: true,
            appearance: Appearance::System,
        }
    }
}

impl Settings {
    pub fn path() -> PathBuf {
        dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("ContainerUI").join("settings.json")
    }

    /// Loads settings, falling back to defaults (and, on Windows, to the WinUI app's choices) when there are none.
    pub fn load() -> Self {
        let path = Self::path();
        if let Ok(text) = std::fs::read_to_string(&path)
            && let Ok(mut s) = serde_json::from_str::<Settings>(&text) {
                s.fill_missing_engines();
                return s;
            }
        let mut s = Self::default();
        s.import_winui();
        s
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let path = Self::path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }

    /// Engines added in a later version show up in older settings files too.
    fn fill_missing_engines(&mut self) {
        for d in default_engines() {
            if !self.engines.iter().any(|e| e.id == d.id) {
                self.engines.push(d);
            }
        }
    }

    pub fn engine(&self, id: &str) -> Option<&EngineConfig> {
        self.engines.iter().find(|e| e.id == id)
    }

    pub fn enabled_engines(&self) -> impl Iterator<Item = &EngineConfig> {
        self.engines.iter().filter(|e| e.enabled)
    }

    pub fn shell_list(&self) -> Vec<String> {
        crate::util::parse_shell_list(&self.shells)
    }

    /// The WinUI app keeps its settings in %LOCALAPPDATA%\ContainerUI\settings.json. Reuse its choices once.
    fn import_winui(&mut self) {
        if !cfg!(windows) {
            return;
        }
        let Some(dir) = dirs::data_local_dir() else { return };
        let Ok(text) = std::fs::read_to_string(dir.join("ContainerUI").join("settings.json")) else { return };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return };
        let s = |p: &str| v.pointer(p).and_then(|x| x.as_str()).map(str::to_string);
        let b = |p: &str| v.pointer(p).and_then(|x| x.as_bool());
        for e in &mut self.engines {
            match e.kind {
                EngineKind::DockerWsl => {
                    if let Some(x) = s("/DockerWsl/Distro") { e.machine = x }
                    if let Some(x) = s("/DockerWsl/Socket") { e.endpoint = x }
                    if let Some(x) = b("/DockerWsl/Enabled") { e.enabled = x }
                }
                EngineKind::DockerDesktop => {
                    if let Some(x) = s("/DockerDesktop/Endpoint") { e.endpoint = x }
                    if let Some(x) = s("/DockerDesktop/CliPath") { e.cli_path = x }
                    if let Some(x) = b("/DockerDesktop/Enabled") { e.enabled = x }
                }
                EngineKind::Podman => {
                    if let Some(x) = s("/Podman/Endpoint") { e.endpoint = x }
                    if let Some(x) = s("/Podman/Machine") { e.machine = x }
                    if let Some(x) = s("/Podman/CliPath") { e.cli_path = x }
                    if let Some(x) = b("/Podman/Enabled") { e.enabled = x }
                }
                _ => {}
            }
        }
        self.default_engine = match s("/DefaultEngine").as_deref() {
            Some("DockerDesktop") => "docker-desktop".into(),
            Some("Podman") => "podman".into(),
            Some("DockerWsl") => "docker-wsl".into(),
            _ => self.default_engine.clone(),
        };
        if let Some(x) = s("/Shells") { self.shells = x }
        if let Some(x) = b("/ShowTimestamps") { self.show_timestamps = x }
        if let Some(x) = b("/AutoStartEngine") { self.start_engine = x }
        if let Some(x) = b("/NotifyOnUnexpectedExit") { self.notify_on_exit = x }
        if let Some(x) = b("/CloseToTray") { self.close_to_tray = x }
    }
}
