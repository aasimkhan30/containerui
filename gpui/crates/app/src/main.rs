//! ContainerUI: a desktop app for containers, images, volumes and networks.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod confirm;
mod login;
mod nav;
mod state;
mod theme;
mod ui;
mod views;
mod workspace;

use containerui_core::settings::Settings;
use gpui_kit::component::TitleBar;
use gpui_kit::*;

use crate::state::AppState;
use crate::workspace::Workspace;

actions!(containerui, [Quit]);

fn main() {
    let settings = Settings::load();
    login::refresh(settings.launch_at_login);
    gpui_kit::application().with_assets(assets::AppAssets).run(move |cx| {
        gpui_kit::init(cx);
        theme::apply(settings.appearance, cx);
        workspace::bind_keys(cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.bind_keys([KeyBinding::new(cmd!("q"), Quit, None)]);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let state = cx.new(|cx| AppState::new(settings, cx));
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
        cx.activate(true);
    });
}
