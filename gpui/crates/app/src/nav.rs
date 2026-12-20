//! Requests from a screen to open or show something elsewhere in the window.

use std::rc::Rc;

use gpui_kit::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    Containers,
    Images,
    Volumes,
    Networks,
    Engines,
    Tasks,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ContainerTab {
    #[default]
    Overview,
    Logs,
    Files,
    Env,
    Inspect,
}

#[derive(Clone, Debug, Default)]
pub struct RunPrefill {
    pub image: Option<String>,
    pub name: Option<String>,
}

#[derive(Clone, Debug)]
pub enum Nav {
    OpenContainer(String, Option<ContainerTab>),
    Run(RunPrefill),
    ShowImage(String),
    ShowVolume(String),
    ShowNetwork(String),
    ShowEngine(String),
    /// A setting, by its ID in [`crate::views::settings::ENTRIES`].
    ShowSetting(&'static str),
}

/// Lets menus and other non-view code ask the window to navigate.
pub type Navigate = Rc<dyn Fn(Nav, &mut Window, &mut App)>;
