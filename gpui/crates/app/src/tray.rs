//! The tray icon: open the window, start, restart or switch the engine, and quit.
//!
//! On Linux it's a StatusNotifierItem, which KDE Plasma shows, and GNOME too with the AppIndicator
//! extension that Ubuntu turns on by default. On Windows it's in the notification area. macOS doesn't have one yet.

use containerui_core::hub::EngineStatus;
use futures::channel::mpsc::UnboundedSender;
use gpui_kit::*;

use crate::state::AppState;

/// What the tray, or another launch of ContainerUI, asks of the app. They arrive on the main thread.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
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
#[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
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

#[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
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
    #[cfg(windows)]
    windows::start(state, commands, cx);
    #[cfg(not(any(target_os = "linux", windows)))]
    let _ = (state, commands, cx);
}

/// Asks the copy already running to show its window. False when it can't be found.
#[cfg(windows)]
pub use windows::ask_to_open;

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

#[cfg(windows)]
mod windows {
    use std::cell::RefCell;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};

    use futures::channel::mpsc::UnboundedSender;
    use gpui_kit::*;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    use windows_sys::core::w;

    use super::{Command, Model};
    use crate::hidden_window::{self, wide};
    use crate::state::AppState;

    /// Something happened to the icon, such as a click.
    const ON_ICON: u32 = WM_APP + 1;
    /// `MODEL` changed.
    const ON_MODEL: u32 = WM_APP + 2;
    /// A later launch asks for the window.
    const ON_OPEN: u32 = WM_APP + 3;

    const OPEN: u32 = 1;
    const START: u32 = 2;
    const RESTART: u32 = 3;
    const QUIT: u32 = 4;
    /// The first engine's menu item; the others follow it.
    const ENGINES: u32 = 100;

    /// What the icon and its menu show. The app writes it; the tray's thread reads it.
    static MODEL: Mutex<Option<Model>> = Mutex::new(None);
    /// The hidden window that owns the icon, once it's there.
    static WINDOW: AtomicIsize = AtomicIsize::new(0);
    /// The broadcast sent when Explorer starts, and has lost every icon.
    static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

    thread_local! {
        static COMMANDS: RefCell<Option<UnboundedSender<Command>>> = const { RefCell::new(None) };
    }

    /// The hidden window's class. Later launches look for it. A build from a cargo target folder has
    /// its own, so it runs next to an installed copy.
    fn class() -> &'static str {
        if crate::login::is_dev_build() { "ContainerUITrayDev" } else { "ContainerUITray" }
    }

    pub fn start(state: &Entity<AppState>, commands: UnboundedSender<Command>, cx: &mut App) {
        let mut shown = Model::of(state.read(cx));
        set_model(shown.clone());
        hidden_window::run(class(), on_message, move |hwnd| {
            COMMANDS.set(Some(commands));
            TASKBAR_CREATED.store(unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }, Ordering::Relaxed);
            WINDOW.store(hwnd as isize, Ordering::Release);
            show(hwnd);
        });
        cx.observe(state, move |state, cx| {
            let model = Model::of(state.read(cx));
            if model != shown {
                shown = model.clone();
                set_model(model);
            }
        })
        .detach();
        // Without this the icon stays until the pointer passes over it.
        cx.on_app_quit(|_| {
            let hwnd = WINDOW.load(Ordering::Acquire) as HWND;
            if !hwnd.is_null() {
                unsafe { Shell_NotifyIconW(NIM_DELETE, &icon_data(hwnd)) };
            }
            async {}
        })
        .detach();
    }

    pub fn ask_to_open() -> bool {
        let class = wide(class());
        unsafe {
            let hwnd = FindWindowW(class.as_ptr(), std::ptr::null());
            if hwnd.is_null() {
                return false;
            }
            // Windows only lets the program the user just started come to the front, unless it passes that on.
            let mut process = 0;
            GetWindowThreadProcessId(hwnd, &mut process);
            AllowSetForegroundWindow(process);
            PostMessageW(hwnd, ON_OPEN, 0, 0) != 0
        }
    }

    fn set_model(model: Model) {
        *MODEL.lock().unwrap() = Some(model);
        let hwnd = WINDOW.load(Ordering::Acquire) as HWND;
        if !hwnd.is_null() {
            unsafe { PostMessageW(hwnd, ON_MODEL, 0, 0) };
        }
    }

    fn model() -> Model {
        MODEL.lock().unwrap().clone().unwrap_or_default()
    }

    fn send(command: Command) {
        COMMANDS.with_borrow(|c| {
            if let Some(c) = c {
                let _ = c.unbounded_send(command);
            }
        });
    }

    fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..unsafe { std::mem::zeroed() } }
    }

    /// Copies as much of the text as fits, keeping the zero at the end.
    fn copy_tip(text: &str, tip: &mut [u16]) {
        let room = tip.len() - 1;
        let mut at = 0;
        for c in text.chars() {
            let mut units = [0; 2];
            let units = c.encode_utf16(&mut units);
            if at + units.len() > room {
                break;
            }
            tip[at..at + units.len()].copy_from_slice(units);
            at += units.len();
        }
        tip[at] = 0;
    }

    fn with_tip(hwnd: HWND) -> NOTIFYICONDATAW {
        let mut data = icon_data(hwnd);
        data.uFlags = NIF_TIP | NIF_SHOWTIP;
        copy_tip(&format!("ContainerUI · {}", model().status), &mut data.szTip);
        data
    }

    /// Adds the icon. If the taskbar isn't there yet, it's added when `TASKBAR_CREATED` arrives.
    fn show(hwnd: HWND) {
        let mut data = with_tip(hwnd);
        data.uFlags |= NIF_ICON | NIF_MESSAGE;
        data.uCallbackMessage = ON_ICON;
        unsafe {
            // The icon build.rs puts in the executable.
            let (width, height) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
            data.hIcon = LoadImageW(GetModuleHandleW(std::ptr::null()), 1 as _, IMAGE_ICON, width, height, LR_SHARED) as HICON;
            let shown = Shell_NotifyIconW(NIM_ADD, &data) != 0;
            if shown {
                data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                Shell_NotifyIconW(NIM_SETVERSION, &data);
            }
            send(Command::Shown(shown));
        }
    }

    unsafe extern "system" fn on_message(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match msg {
            ON_ICON => match lparam as u32 & 0xffff {
                // A click, or Enter or Space on the icon.
                NIN_SELECT | NIN_KEYSELECT => send(Command::Open),
                WM_CONTEXTMENU => open_menu(hwnd, wparam as i16 as i32, (wparam >> 16) as i16 as i32),
                _ => {}
            },
            ON_MODEL => unsafe {
                Shell_NotifyIconW(NIM_MODIFY, &with_tip(hwnd));
            },
            ON_OPEN => send(Command::Open),
            _ if msg != 0 && msg == TASKBAR_CREATED.load(Ordering::Relaxed) => show(hwnd),
            _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
        0
    }

    /// Enter or Space on the icon.
    const NIN_KEYSELECT: u32 = NIN_SELECT | 1;

    /// A menu label shown as written: an ampersand would otherwise mark the next letter as the access key.
    fn label(text: &str) -> Vec<u16> {
        wide(&text.replace('&', "&&"))
    }

    fn open_menu(hwnd: HWND, x: i32, y: i32) {
        let m = model();
        let chosen = unsafe {
            let menu = CreatePopupMenu();
            let add = |menu, id: u32, text: &str, enabled: bool| {
                AppendMenuW(menu, if enabled { MF_STRING } else { MF_STRING | MF_GRAYED }, id as usize, label(text).as_ptr());
            };
            let line = || AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            add(menu, OPEN, "Open ContainerUI", true);
            SetMenuDefaultItem(menu, OPEN, 0);
            line();
            if let Some(name) = &m.engine {
                add(menu, START, &format!("Start {name}"), !m.running && !m.busy);
                add(menu, RESTART, &format!("Restart {name}"), !m.busy);
            }
            if m.engines.len() > 1 {
                // Destroyed with the menu it's in.
                let engines = CreatePopupMenu();
                for (ix, (_, name)) in m.engines.iter().enumerate() {
                    add(engines, ENGINES + ix as u32, name, true);
                }
                if let Some(ix) = m.selected {
                    CheckMenuRadioItem(engines, ENGINES, ENGINES + m.engines.len() as u32 - 1, ENGINES + ix as u32, MF_BYCOMMAND);
                }
                AppendMenuW(menu, MF_POPUP, engines as usize, label("Switch engine").as_ptr());
            }
            if m.engine.is_some() || m.engines.len() > 1 {
                line();
            }
            add(menu, QUIT, "Quit", true);
            // Both are needed for a click elsewhere to close the menu.
            SetForegroundWindow(hwnd);
            let chosen = TrackPopupMenuEx(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, x, y, hwnd, std::ptr::null());
            PostMessageW(hwnd, WM_NULL, 0, 0);
            DestroyMenu(menu);
            chosen as u32
        };
        match chosen {
            OPEN => send(Command::Open),
            START => send(Command::StartEngine),
            RESTART => send(Command::RestartEngine),
            QUIT => send(Command::Quit),
            id if id >= ENGINES => {
                let ix = (id - ENGINES) as usize;
                if m.selected != Some(ix)
                    && let Some((id, _)) = m.engines.get(ix)
                {
                    send(Command::SelectEngine(id.clone()));
                }
            }
            _ => {}
        }
    }

    #[cfg(test)]
    mod tests {
        use super::copy_tip;

        #[test]
        fn a_long_tip_is_cut_between_characters() {
            let mut tip = [1u16; 5];
            // The last character takes two units, and only one is left.
            copy_tip("abc🐳", &mut tip);
            assert_eq!(tip, [97, 98, 99, 0, 1]);
        }
    }
}
