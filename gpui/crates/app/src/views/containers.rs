//! The menus of a container and of a Compose project.

use containerui_core::model::{Container, Key};
use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::*;

use crate::confirm::confirm;
use crate::nav::{ContainerTab, Nav, Navigate, RunPrefill};
use crate::state::{AppState, ComposeAction};
use crate::ui;

/// What can be done with one container. On its own page, what the page has buttons for is left out.
pub fn container_menu(state: Entity<AppState>, nav: Navigate, c: &Container, on_page: bool, menu: PopupMenu) -> PopupMenu {
    let (key, running) = (c.key(), c.is_running());
    // An item's handler, with what it needs.
    let act = |f: fn(&mut AppState, &Key, &mut Context<AppState>)| {
        let (state, key) = (state.clone(), key.clone());
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| state.update(cx, |s, cx| f(s, &key, cx))
    };
    let go = |to: Nav| {
        let nav = nav.clone();
        move |_: &ClickEvent, w: &mut Window, cx: &mut App| nav(to.clone(), w, cx)
    };
    let menu = if on_page {
        menu
    } else {
        menu.item(PopupMenuItem::new("Logs").icon(ui::icon(IconName::ScrollText)).on_click(go(Nav::OpenContainer(key.clone(), Some(ContainerTab::Logs)))))
            .item(PopupMenuItem::new("Files").icon(ui::icon(IconName::Folder)).disabled(!running).on_click(go(Nav::OpenContainer(key.clone(), Some(ContainerTab::Files)))))
            .item(PopupMenuItem::new("Details").icon(ui::icon(IconName::Info)).on_click(go(Nav::OpenContainer(key.clone(), Some(ContainerTab::Details)))))
            .item(PopupMenuItem::new("Terminal").icon(ui::icon(IconName::SquareTerminal)).disabled(!running).on_click(act(AppState::open_terminal)))
            .separator()
            .item(if running {
                PopupMenuItem::new("Stop").icon(ui::icon(IconName::Square)).on_click(act(AppState::stop_container))
            } else {
                PopupMenuItem::new("Start").icon(ui::icon(IconName::Play)).on_click(act(AppState::start_container))
            })
    };
    let again = RunPrefill { image: Some(c.image.clone()), name: None, engine: Some(c.engine.clone()) };
    let copy = c.id.clone();
    let (state, name) = (state.clone(), c.name.clone());
    menu.item(PopupMenuItem::new("Restart").icon(ui::icon(IconName::RotateCw)).on_click(act(AppState::restart_container)))
        .item(PopupMenuItem::new("Run another like this").icon(ui::icon(IconName::Plus)).on_click(go(Nav::Run(again))))
        .item(PopupMenuItem::new("Copy ID").icon(ui::icon(IconName::Copy)).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))))
        .separator()
        .item(PopupMenuItem::new("Delete").icon(ui::icon(IconName::Trash)).danger().on_click(move |_, w, cx| {
            let (s, key) = (state.clone(), key.clone());
            confirm(&state, format!("Delete {name}?"), "Its files are removed too. Volumes are kept.", "Delete", w, cx, move |_, cx| {
                s.update(cx, |s, cx| s.remove_container(&key, cx))
            });
        }))
}

/// Start, stop, restart or take down every container in a Compose project.
pub fn project_menu(state: Entity<AppState>, project: String, engine: String, menu: PopupMenu) -> PopupMenu {
    let act = move |a: ComposeAction| {
        let (s, p, e) = (state.clone(), project.clone(), engine.clone());
        move |_: &ClickEvent, w: &mut Window, cx: &mut App| {
            if a == ComposeAction::Down {
                let (s2, p2, e2) = (s.clone(), p.clone(), e.clone());
                confirm(&s, format!("Take down {p}?"), "Its containers and networks are removed. Volumes are kept.", "Take down", w, cx, move |_, cx| {
                    s2.update(cx, |s, cx| s.compose(&e2, &p2, a, cx))
                });
            } else {
                s.update(cx, |s, cx| s.compose(&e, &p, a, cx));
            }
        }
    };
    menu.item(PopupMenuItem::new("Start all").icon(ui::icon(IconName::Play)).on_click(act(ComposeAction::Start)))
        .item(PopupMenuItem::new("Stop all").icon(ui::icon(IconName::Square)).on_click(act(ComposeAction::Stop)))
        .item(PopupMenuItem::new("Restart all").icon(ui::icon(IconName::RotateCw)).on_click(act(ComposeAction::Restart)))
        .separator()
        .item(PopupMenuItem::new("Take down").icon(ui::icon(IconName::Trash)).danger().on_click(act(ComposeAction::Down)))
}
