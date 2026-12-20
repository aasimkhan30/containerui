//! The tray icon: open the window, start, restart or switch the engine, and quit.
//!
//! On Linux it's a StatusNotifierItem, which KDE Plasma shows, and GNOME too with the AppIndicator
//! extension that Ubuntu turns on by default. Windows and macOS don't have one yet.

use containerui_core::hub::EngineStatus;
use futures::channel::mpsc::UnboundedSender;
use gpui_kit::*;

use crate::state::AppState;

/// What the tray, or another launch of ContainerUI, asks of the app. They arrive on the main thread.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub enum Command {
    Open,
    StartEngine,
    RestartEngine,
    SelectEngine(String),
    Quit,
    /// The tray icon appeared, or went away because the desktop stopped showing tray icons.
    Shown(bool),
}

/// What the tray shows, taken from the app's state. The tray is only told when this changes.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub struct Model {
    /// The selected engine and how it is, such as "Docker running".
    pub status: String,
    pub engine: Option<String>,
    pub running: bool,
    /// Starting or restarting, when neither can be asked for again.
    pub busy: bool,
    /// The engines to switch between, by ID and name.
    pub engines: Vec<(String, String)>,
    pub selected: Option<usize>,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
impl Model {
    pub fn of(state: &AppState) -> Self {
        let current = state.current_engine();
        let how = match state.status {
            EngineStatus::Running => "running",
            EngineStatus::Starting => "starting",
            EngineStatus::Restarting => "restarting",
            EngineStatus::Connecting => "connecting",
            EngineStatus::Stopped(_) | EngineStatus::Error(_) => "not running",
        };
        let engines: Vec<(String, String)> = state.settings.enabled_engines().map(|e| (e.id.clone(), e.name.clone())).collect();
        let selected = current.as_ref().and_then(|c| engines.iter().position(|(id, _)| *id == c.id));
        Self {
            status: current.as_ref().map_or_else(|| "No engine selected".into(), |c| format!("{} {how}", c.name)),
            engine: current.map(|c| c.name),
            running: state.is_running(),
            busy: matches!(state.status, EngineStatus::Starting | EngineStatus::Restarting),
            engines,
            selected,
        }
    }
}

/// Puts the icon in the tray and keeps it in step with the app. Sends [`Command::Shown`] once it's showing.
pub fn start(state: &Entity<AppState>, commands: UnboundedSender<Command>, cx: &mut App) {
    #[cfg(target_os = "linux")]
    linux::start(state, commands, cx);
    #[cfg(not(target_os = "linux"))]
    let _ = (state, commands, cx);
}

#[cfg(target_os = "linux")]
mod linux {
    use std::sync::LazyLock;

    use futures::StreamExt;
    use futures::channel::mpsc::{self, UnboundedSender};
    use gpui_kit::*;
    use ksni::TrayMethods as _;
    use ksni::menu::{MenuItem, RadioGroup, RadioItem, StandardItem, SubMenu};

    use super::{Command, Model};
    use crate::state::AppState;

    /// The app icon at a few sizes, as ARGB32 in network byte order, as the specification asks.
    static ICONS: LazyLock<Vec<ksni::Icon>> = LazyLock::new(|| {
        let Ok(icon) = image::load_from_memory_with_format(include_bytes!("../assets/icon.png"), image::ImageFormat::Png) else {
            return vec![];
        };
        [32, 64, 256]
            .into_iter()
            .map(|size| {
                let mut data = icon.resize_exact(size, size, image::imageops::FilterType::Lanczos3).into_rgba8().into_vec();
                for pixel in data.as_chunks_mut::<4>().0 {
                    pixel.rotate_right(1);
                }
                ksni::Icon { width: size as i32, height: size as i32, data }
            })
            .collect()
    });

    /// A menu label shown as written: an underscore would otherwise mark the next letter as the access key.
    fn label(text: &str) -> String {
        text.replace('_', "__")
    }

    struct Tray {
        model: Model,
        commands: UnboundedSender<Command>,
    }

    impl Tray {
        fn send(&self, command: Command) {
            let _ = self.commands.unbounded_send(command);
        }
    }

    impl ksni::Tray for Tray {
        fn id(&self) -> String {
            "containerui".into()
        }

        fn title(&self) -> String {
            "ContainerUI".into()
        }

        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            ICONS.clone()
        }

        fn tool_tip(&self) -> ksni::ToolTip {
            ksni::ToolTip { title: "ContainerUI".into(), description: self.model.status.clone(), ..Default::default() }
        }

        fn activate(&mut self, _x: i32, _y: i32) {
            self.send(Command::Open);
        }

        fn watcher_online(&self) {
            self.send(Command::Shown(true));
        }

        /// Keep the service running, so the icon comes back with the desktop's tray.
        fn watcher_offline(&self, _reason: ksni::OfflineReason) -> bool {
            self.send(Command::Shown(false));
            true
        }

        fn menu(&self) -> Vec<MenuItem<Self>> {
            let m = &self.model;
            let mut items: Vec<MenuItem<Self>> = vec![
                StandardItem { label: "Open ContainerUI".into(), activate: Box::new(|t: &mut Self| t.send(Command::Open)), ..Default::default() }.into(),
                MenuItem::Separator,
            ];
            if let Some(name) = &m.engine {
                items.push(
                    StandardItem {
                        label: label(&format!("Start {name}")),
                        enabled: !m.running && !m.busy,
                        activate: Box::new(|t: &mut Self| t.send(Command::StartEngine)),
                        ..Default::default()
                    }
                    .into(),
                );
                items.push(
                    StandardItem {
                        label: label(&format!("Restart {name}")),
                        enabled: !m.busy,
                        activate: Box::new(|t: &mut Self| t.send(Command::RestartEngine)),
                        ..Default::default()
                    }
                    .into(),
                );
            }
            if m.engines.len() > 1 {
                let switch = RadioGroup {
                    selected: m.selected.unwrap_or(usize::MAX),
                    select: Box::new(|t: &mut Self, ix| {
                        if t.model.selected != Some(ix)
                            && let Some((id, _)) = t.model.engines.get(ix)
                        {
                            t.send(Command::SelectEngine(id.clone()));
                        }
                    }),
                    options: m.engines.iter().map(|(_, name)| RadioItem { label: label(name), ..Default::default() }).collect(),
                };
                items.push(SubMenu { label: "Switch engine".into(), submenu: vec![switch.into()], ..Default::default() }.into());
            }
            items.push(MenuItem::Separator);
            items.push(
                StandardItem {
                    label: "Quit".into(),
                    icon_name: "application-exit".into(),
                    activate: Box::new(|t: &mut Self| t.send(Command::Quit)),
                    ..Default::default()
                }
                .into(),
            );
            items
        }
    }

    pub fn start(state: &Entity<AppState>, commands: UnboundedSender<Command>, cx: &mut App) {
        let mut shown = Model::of(state.read(cx));
        let tray = Tray { model: shown.clone(), commands: commands.clone() };
        let state = state.clone();
        cx.spawn(async move |cx| {
            let handle = match tray.spawn().await {
                Ok(handle) => handle,
                Err(e) => {
                    eprintln!("ContainerUI: no tray icon: {e}");
                    return;
                }
            };
            let _ = commands.unbounded_send(Command::Shown(true));
            // One task applies changes, so they reach the tray in order.
            let (models, mut changes) = mpsc::unbounded::<Model>();
            cx.background_executor()
                .spawn(async move {
                while let Some(model) = changes.next().await {
                    if handle.update(|t| t.model = model).await.is_none() {
                        break;
                    }
                }
            })
            .detach();
            cx.update(|cx| {
                cx.observe(&state, move |state, cx| {
                    let model = Model::of(state.read(cx));
                    if model != shown {
                        shown = model.clone();
                        let _ = models.unbounded_send(model);
                    }
                })
                .detach();
            });
        })
        .detach();
    }
}
