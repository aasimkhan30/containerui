//! Asking before something that can't be undone.

use std::rc::Rc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::dialog::DialogButtonProps;
use gpui_kit::*;

use crate::state::AppState;

/// Runs `action` straight away, or after the user confirms when Settings asks for that.
pub fn confirm(
    state: &Entity<AppState>,
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    ok: &'static str,
    window: &mut Window,
    cx: &mut App,
    action: impl Fn(&mut Window, &mut App) + 'static,
) {
    ask(state, title, description, ok, ButtonVariant::Danger, window, cx, action);
}

/// [`confirm`], for something disruptive rather than destructive, such as an update.
#[allow(clippy::too_many_arguments)]
pub fn ask(
    state: &Entity<AppState>,
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    ok: &'static str,
    variant: ButtonVariant,
    window: &mut Window,
    cx: &mut App,
    action: impl Fn(&mut Window, &mut App) + 'static,
) {
    if !state.read(cx).settings.confirm_destructive {
        action(window, cx);
        return;
    }
    let title: SharedString = title.into();
    let description: SharedString = description.into();
    let action = Rc::new(action);
    window.open_alert_dialog(cx, move |dialog, _, _| {
        let action = action.clone();
        dialog
            .title(title.clone())
            .description(description.clone())
            .button_props(DialogButtonProps::default().ok_text(ok).ok_variant(variant).cancel_text("Cancel").show_cancel(true))
            .on_ok(move |_, window, cx| {
                action(window, cx);
                true
            })
    });
}
