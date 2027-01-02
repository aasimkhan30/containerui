//! App settings, saved as JSON in the user's config folder.

use std::collections::BTreeMap;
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

/// What a list is sorted by.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SortBy {
    pub column: String,
    #[serde(default)]
    pub descending: bool,
}

/// How the user arranged a list. Columns are by their key, and only those that were changed are in it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListLayout {
    pub shown: BTreeMap<String, bool>,
    pub widths: BTreeMap<String, f32>,
    pub sort: Option<SortBy>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub engines: Vec<EngineConfig>,
    /// The engine new containers run on.
    pub default_engine: String,
    /// From before each engine had its own "start with ContainerUI". Read once, then dropped.
    #[serde(skip_serializing)]
    pub(crate) start_engine: Option<bool>,
    pub launch_at_login: bool,
    /// Keep running in the tray when the window is closed, where there is a tray icon.
    pub close_to_tray: bool,
    /// Shells to try, in order, when opening a terminal in a container.
    pub shells: String,
    pub show_timestamps: bool,
    /// Ask before deleting or stopping things.
    pub confirm_destructive: bool,
    pub notify_on_exit: bool,
    pub appearance: Appearance,
    /// Look for newer versions of the engines while they run.
    pub check_updates: bool,
    /// Suggest images from Docker Hub, which sends it what is typed in the Image box.
    pub suggest_images: bool,
    /// The lists the user arranged, by name, such as "containers".
    pub lists: BTreeMap<String, ListLayout>,
}

impl Default for Settings {
    fn default() -> Self {
        let mut engines = default_engines();
        if let Some(e) = engines.first_mut() {
            e.start_with_app = true;
        }
        Self {
            default_engine: engines.first().map(|e| e.id.clone()).unwrap_or_default(),
            engines,
            start_engine: None,
            launch_at_login: false,
            close_to_tray: true,
            shells: "bash, sh".into(),
            show_timestamps: true,
            confirm_destructive: true,
            notify_on_exit: true,
            appearance: Appearance::System,
            check_updates: true,
            suggest_images: true,
            lists: BTreeMap::new(),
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
            && let Ok(s) = Self::parse(&text) {
                return s;
            }
        let mut s = Self::default();
        s.import_winui();
        s
    }

    /// Reads a settings file, including one from an earlier version.
    fn parse(text: &str) -> serde_json::Result<Self> {
        let mut s: Settings = serde_json::from_str(text)?;
        if let Some(start) = s.start_engine.take() {
            s.set_start_default(start);
        }
        s.fill_missing_engines();
        Ok(s)
    }

    fn set_start_default(&mut self, start: bool) {
        let id = self.default_engine.clone();
        for e in &mut self.engines {
            e.start_with_app = start && e.id == id;
        }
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

    /// The engine to run new containers on: the one chosen for it, or the first that is turned on.
    pub fn engine_for_new(&self) -> Option<&EngineConfig> {
        self.engine(&self.default_engine).filter(|e| e.enabled).or_else(|| self.enabled_engines().next())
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
        self.set_start_default(b("/AutoStartEngine").unwrap_or(true));
        if let Some(x) = b("/NotifyOnUnexpectedExit") { self.notify_on_exit = x }
        if let Some(x) = b("/CloseToTray") { self.close_to_tray = x }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = r#"{
        "engines": [
            { "id": "docker-wsl", "kind": "DockerWsl", "name": "Docker in WSL", "enabled": true, "endpoint": "/var/run/docker.sock", "machine": "Ubuntu", "cli_path": "" },
            { "id": "podman", "kind": "Podman", "name": "Podman", "enabled": true, "endpoint": "npipe:////./pipe/podman", "machine": "m", "cli_path": "" }
        ],
        "default_engine": "podman", "start_engine": true, "launch_at_login": true, "shells": "zsh", "explorer_width": 290.0, "show_explorer": true
    }"#;

    #[test]
    fn an_older_file_starts_the_engine_it_did_before() {
        let s = Settings::parse(OLD).unwrap();
        assert_eq!(s.engines.iter().filter(|e| e.start_with_app).map(|e| e.id.as_str()).collect::<Vec<_>>(), ["podman"]);
        assert!(s.launch_at_login && s.check_updates && s.suggest_images && s.close_to_tray);
        assert_eq!(s.shells, "zsh");
        let off = Settings::parse(&OLD.replace("\"start_engine\": true", "\"start_engine\": false")).unwrap();
        assert!(off.engines.iter().all(|e| !e.start_with_app));
    }

    #[test]
    fn saving_keeps_each_engines_choice() {
        let mut s = Settings::parse(OLD).unwrap();
        s.engines[0].start_with_app = true;
        s.engines[1].start_with_app = false;
        let text = serde_json::to_string(&s).unwrap();
        assert!(!text.contains("start_engine"));
        assert_eq!(Settings::parse(&text).unwrap(), s);
    }

    #[test]
    fn new_containers_go_to_an_engine_that_is_on() {
        let mut s = Settings::parse(OLD).unwrap();
        assert_eq!(s.engine_for_new().unwrap().id, "podman");
        s.engines[1].enabled = false;
        assert_eq!(s.engine_for_new().unwrap().id, "docker-wsl");
    }
}
