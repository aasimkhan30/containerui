//! ContainerUI: a desktop app for containers, images, volumes and networks.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod confirm;
#[cfg(windows)]
mod hidden_window;
mod instance;
mod login;
mod nav;
mod presence;
mod state;
mod theme;
mod tray;
mod ui;
mod views;
mod workspace;

use containerui_core::settings::Settings;
use futures::StreamExt;
use gpui_kit::component::TitleBar;
use gpui_kit::*;

use crate::state::{AppState, Notice};
use crate::tray::Command;
use crate::workspace::Workspace;

actions!(containerui, [Quit]);

fn main() {
    // What the tray, and later launches handing over to this one, ask for.
    let (commands, mut requests) = futures::channel::mpsc::unbounded::<Command>();
    let _instance = match instance::claim(commands.clone()) {
        instance::Claim::First(guard) => guard,
        instance::Claim::Elsewhere => return,
    };

    let settings = Settings::load();
    login::refresh(settings.launch_at_login);
    gpui_kit::application().with_assets(assets::AppAssets).run(move |cx| {
        gpui_kit::init(cx);
        theme::apply(settings.appearance, cx);
        workspace::bind_keys(cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.bind_keys([KeyBinding::new(cmd!("q"), Quit, None)]);

        let state = cx.new(|cx| AppState::new(settings, cx));
        // GPUI would quit when the last window closes on Linux and Windows. This decides instead, so
        // ContainerUI can stay in the tray.
        cx.set_quit_mode(QuitMode::Explicit);
        let st = state.clone();
        cx.on_window_closed(move |cx, _| {
            if cx.windows().is_empty() {
                st.update(cx, |s, cx| s.set_window_visible(false, cx));
                if !st.read(cx).stays_in_tray() {
                    cx.quit();
                }
            }
        })
        .detach();

        // With the window closed to the tray, what it would have shown goes to the desktop instead.
        let mut posted = 0u64;
        cx.subscribe(&state, move |_, notice: &Notice, cx| {
            if cx.windows().is_empty() {
                posted += 1;
                cx.show_system_notification(SystemNotification {
                    tag: format!("containerui-{posted}").into(),
                    title: "ContainerUI".into(),
                    body: notice.message.clone().into(),
                    actions: vec![],
                });
            }
        })
        .detach();

        let st = state.clone();
        cx.spawn(async move |cx| {
            while let Some(command) = requests.next().await {
                cx.update(|cx| run_command(command, &st, cx));
            }
        })
        .detach();
        tray::start(&state, commands, cx);
        presence::watch(&state, cx);

        open_window(state, cx);
        cx.activate(true);
    });
}

fn run_command(command: Command, state: &Entity<AppState>, cx: &mut App) {
    match command {
        Command::Open => show_window(state, cx),
        Command::StartEngine => state.update(cx, |s, cx| s.start_engine(cx)),
        Command::RestartEngine => state.update(cx, |s, cx| s.restart_engine(cx)),
        Command::SelectEngine(id) => state.update(cx, |s, cx| s.select_engine(&id, cx)),
        Command::Quit => cx.quit(),
        Command::Shown(shown) => state.update(cx, |s, cx| {
            s.tray = shown;
            cx.notify();
        }),
    }
}

/// Brings the window to the front, or opens it again after it was closed to the tray.
fn show_window(state: &Entity<AppState>, cx: &mut App) {
    match cx.windows().into_iter().next() {
        Some(window) => {
            let _ = window.update(cx, |_, window, _| window.activate_window());
        }
        None => open_window(state.clone(), cx),
    }
    cx.activate(true);
}

fn open_window(state: Entity<AppState>, cx: &mut App) {
    let initial = size(px(1440.), px(900.));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, initial, cx)),
        window_min_size: Some(gpui_kit::size(px(960.), px(600.))),
        app_id: Some("containerui".into()),
        ..TitleBar::window_options()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        window.set_window_title("ContainerUI");
        cx.new(|cx| Workspace::new(state, window, cx))
    })
    .detach_and_log_err(cx);
}
