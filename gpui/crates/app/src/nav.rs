//! Requests from a screen to open or show something elsewhere in the window.

use std::rc::Rc;

use containerui_core::model::Key;
use gpui_kit::*;

/// The four lists at the top of the sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    Containers,
    Images,
    Volumes,
    Networks,
}

impl Section {
    pub const ALL: [Section; 4] = [Self::Containers, Self::Images, Self::Volumes, Self::Networks];

    pub fn label(self) -> &'static str {
        match self {
            Self::Containers => "Containers",
            Self::Images => "Images",
            Self::Volumes => "Volumes",
            Self::Networks => "Networks",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ContainerTab {
    #[default]
    Logs,
    Files,
    Details,
}

#[derive(Clone, Debug, Default)]
pub struct RunPrefill {
    pub image: Option<String>,
    pub name: Option<String>,
    /// The engine to run on, when it was picked already.
    pub engine: Option<String>,
}

#[derive(Clone, Debug)]
pub enum Nav {
    List(Section),
    OpenContainer(Key, Option<ContainerTab>),
    Run(RunPrefill),
    ShowImage(Key),
    ShowVolume(Key),
    ShowNetwork(Key),
    /// The Engines page, with one engine's setup open when it is given.
    Engines(Option<String>),
}

/// Lets menus and other non-view code ask the window to navigate.
pub type Navigate = Rc<dyn Fn(Nav, &mut Window, &mut App)>;
