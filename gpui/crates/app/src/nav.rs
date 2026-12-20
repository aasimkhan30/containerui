//! Requests from a screen to open or show something elsewhere in the window.

use std::rc::Rc;

use gpui_kit::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    Containers,
    Images,
    Volumes,
    Networks,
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
    Show(Section),
    ShowImage(String),
    ShowVolume(String),
    ShowNetwork(String),
}

/// Lets table delegates and other non-view code ask the window to navigate.
pub type Navigate = Rc<dyn Fn(Nav, &mut Window, &mut App)>;

/// A `Navigate` that re-emits through a view's events.
pub fn emitter<V: EventEmitter<Nav> + 'static>(cx: &Context<V>) -> Navigate {
    let view = cx.entity().downgrade();
    Rc::new(move |nav, _, cx| {
        let _ = view.update(cx, |_, cx| cx.emit(nav));
    })
}
