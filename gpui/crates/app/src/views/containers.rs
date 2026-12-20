//! Containers as the explorer shows them: grouped by Compose project, filtered by state, and
//! the menus their rows open.

use std::collections::BTreeMap;

use containerui_core::model::Container;
use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::*;

use crate::confirm::confirm;
use crate::nav::{ContainerTab, Nav, Navigate, RunPrefill};
use crate::state::{AppState, ComposeAction};
use crate::ui;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    All,
    Running,
    Stopped,
}

impl Filter {
    pub fn keeps(self, c: &Container) -> bool {
        match self {
            Filter::All => true,
            Filter::Running => c.is_running(),
            Filter::Stopped => !c.is_running(),
        }
    }
}

pub const STANDALONE: &str = "Standalone";

/// Containers grouped by Compose project, projects first, standalone containers last.
pub fn groups(list: &[Container]) -> Vec<(String, bool, Vec<Container>)> {
    let mut projects: BTreeMap<String, Vec<Container>> = BTreeMap::new();
    let mut standalone = vec![];
    for c in list {
        match c.compose_project() {
            Some(p) => projects.entry(p.to_string()).or_default().push(c.clone()),
            None => standalone.push(c.clone()),
        }
    }
    let mut out: Vec<(String, bool, Vec<Container>)> = projects.into_iter().map(|(k, v)| (k, true, v)).collect();
    if !standalone.is_empty() {
        out.push((STANDALONE.into(), false, standalone));
    }
    out
}

/// What can be done with one container: open it, start or stop it, delete it, and so on.
pub fn container_menu(state: Entity<AppState>, nav: Navigate, c: Container, menu: PopupMenu) -> PopupMenu {
    let id = c.id.clone();
    let running = c.is_running();
    let (s1, s2, s3, s4) = (state.clone(), state.clone(), state.clone(), state.clone());
    let (i1, i2, i3, i4, i5, i6) = (id.clone(), id.clone(), id.clone(), id.clone(), id.clone(), id.clone());
    let (n1, n2, n3) = (nav.clone(), nav.clone(), nav.clone());
    let name = c.name.clone();
    let image = c.image.clone();
    menu.item(PopupMenuItem::new("Open").icon(ui::icon(IconName::PanelRight)).on_click(move |_, w, cx| n1(Nav::OpenContainer(i1.clone(), None), w, cx)))
        .item(PopupMenuItem::new("Logs").icon(ui::icon(IconName::ScrollText)).on_click(move |_, w, cx| {
            n2(Nav::OpenContainer(i2.clone(), Some(ContainerTab::Logs)), w, cx)
        }))
        .item(PopupMenuItem::new("Open terminal").icon(ui::icon(IconName::SquareTerminal)).disabled(!running).on_click(move |_, _, cx| {
            s1.update(cx, |s, cx| s.open_terminal(&i3, cx))
        }))
        .separator()
        .item(PopupMenuItem::new(if running { "Stop" } else { "Start" }).icon(ui::icon(if running { IconName::Square } else { IconName::Play })).on_click(
            move |_, _, cx| s2.update(cx, |s, cx| if running { s.stop_container(&i4, cx) } else { s.start_container(&i4, cx) }),
        ))
        .item(PopupMenuItem::new("Restart").icon(ui::icon(IconName::RotateCw)).on_click(move |_, _, cx| s3.update(cx, |s, cx| s.restart_container(&i5, cx))))
        .item(PopupMenuItem::new("Run another like this").icon(ui::icon(IconName::Copy)).on_click(move |_, w, cx| {
            n3(Nav::Run(RunPrefill { image: Some(image.clone()), name: None }), w, cx)
        }))
        .separator()
        .item(PopupMenuItem::new("Delete").icon(ui::icon(IconName::Trash)).danger().on_click(move |_, w, cx| {
            let s = s4.clone();
            let id = i6.clone();
            confirm(&s4, format!("Delete {name}?"), "Its files are removed too. Volumes are kept.", "Delete", w, cx, move |_, cx| {
                s.update(cx, |s, cx| s.remove_container(&id, cx))
            });
        }))
}

/// Start, stop, restart or take down every container in a Compose project.
pub fn project_menu(state: Entity<AppState>, project: String, menu: PopupMenu) -> PopupMenu {
    let act = move |a: ComposeAction| {
        let s = state.clone();
        let p = project.clone();
        move |_: &ClickEvent, w: &mut Window, cx: &mut App| {
            if a == ComposeAction::Down {
                let s2 = s.clone();
                let p2 = p.clone();
                confirm(&s, format!("Take down {p}?"), "Its containers and networks are removed. Volumes are kept.", "Take down", w, cx, move |_, cx| {
                    s2.update(cx, |s, cx| s.compose(&p2, a, cx))
                });
            } else {
                s.update(cx, |s, cx| s.compose(&p, a, cx));
            }
        }
    };
    menu.item(PopupMenuItem::new("Start all").icon(ui::icon(IconName::Play)).on_click(act(ComposeAction::Start)))
        .item(PopupMenuItem::new("Stop all").icon(ui::icon(IconName::Square)).on_click(act(ComposeAction::Stop)))
        .item(PopupMenuItem::new("Restart all").icon(ui::icon(IconName::RotateCw)).on_click(act(ComposeAction::Restart)))
        .separator()
        .item(PopupMenuItem::new("Take down").icon(ui::icon(IconName::Trash)).danger().on_click(act(ComposeAction::Down)))
}
