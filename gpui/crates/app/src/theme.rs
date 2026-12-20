//! GPUI Kit's own light and dark themes, and the names the screens use for their colours.

use std::sync::RwLock;

use containerui_core::settings::Appearance;

use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};
use gpui_kit::*;

/// The theme's colours, read whenever the theme changes, so code without a context can use them.
#[derive(Clone, Copy)]
struct Colors {
    chrome: Hsla,
    panel: Hsla,
    editor: Hsla,
    code: Hsla,
    hover: Hsla,
    selected: Hsla,
    border: Hsla,
    text: Hsla,
    muted: Hsla,
    accent: Hsla,
    green: Hsla,
    red: Hsla,
    yellow: Hsla,
    grey: Hsla,
}

static COLORS: RwLock<Option<Colors>> = RwLock::new(None);

fn colors() -> Colors {
    COLORS.read().unwrap().expect("theme::apply runs before anything is drawn")
}

/// Colours by what they are for, taken from the theme.
pub struct Palette;

impl Palette {
    pub fn chrome() -> Hsla { colors().chrome }
    pub fn panel() -> Hsla { colors().panel }
    pub fn editor() -> Hsla { colors().editor }
    /// Behind logs, file previews and other monospaced text.
    pub fn code() -> Hsla { colors().code }
    pub fn hover() -> Hsla { colors().hover }
    pub fn selected() -> Hsla { colors().selected }
    pub fn border() -> Hsla { colors().border }
    pub fn divider() -> Hsla { colors().border }
    pub fn text() -> Hsla { colors().text }
    pub fn text2() -> Hsla { colors().text.opacity(0.85) }
    pub fn muted() -> Hsla { colors().muted }
    pub fn faint() -> Hsla { colors().muted.opacity(0.7) }
    pub fn accent() -> Hsla { colors().accent }
    pub fn green() -> Hsla { colors().green }
    pub fn green_bg() -> Hsla { colors().green.opacity(0.15) }
    pub fn red() -> Hsla { colors().red }
    pub fn red_text() -> Hsla { colors().red }
    pub fn red_bg() -> Hsla { colors().red.opacity(0.15) }
    pub fn yellow() -> Hsla { colors().yellow }
    pub fn yellow_bg() -> Hsla { colors().yellow.opacity(0.15) }
    pub fn grey_bg() -> Hsla { colors().grey }
    pub fn folder() -> Hsla { colors().yellow }
}

/// Switches to GPUI Kit's light or dark theme, keeps only the app's sizes, reads its colours and
/// redraws every window. For [`Appearance::System`] it follows what the system uses now.
pub fn apply(appearance: Appearance, cx: &mut App) {
    let mode = match appearance {
        Appearance::System => ThemeMode::from(cx.window_appearance()),
        Appearance::Light => ThemeMode::Light,
        Appearance::Dark => ThemeMode::Dark,
    };
    Theme::change(mode, None, cx);
    Theme::update(cx, |t| {
        // GPUI Kit sizes its components in rems, and its usual text is 0.875 rem: 15 px makes that
        // VS Code's 13 px.
        t.font_size = px(15.);
        t.mono_font_size = px(12.);
        t.radius = px(4.);
        t.radius_lg = px(6.);
        t.shadow = false;
    });
    let t = cx.theme();
    *COLORS.write().unwrap() = Some(Colors {
        chrome: t.title_bar,
        panel: t.sidebar,
        editor: t.background,
        code: t.title_bar,
        hover: t.list_hover,
        // The light theme's own selection is nearly white on white.
        selected: if t.mode.is_dark() { t.list_active } else { t.blue.opacity(0.14) },
        border: t.border,
        text: t.foreground,
        muted: t.muted_foreground,
        accent: t.blue,
        green: t.green,
        red: t.red,
        yellow: t.yellow,
        grey: t.muted,
    });
    cx.refresh_windows();
}
