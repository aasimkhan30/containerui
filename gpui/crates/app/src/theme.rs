//! The dark palette from the mock (Zed's One Dark), applied over GPUI Kit's dark theme.

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;

pub fn hex(v: u32) -> Hsla {
    rgb(v).into()
}

pub fn hexa(v: u32) -> Hsla {
    rgba(v).into()
}

/// Colours the theme has no slot for.
pub struct Palette;

impl Palette {
    pub fn chrome() -> Hsla { hex(0x3b414d) }
    pub fn panel() -> Hsla { hex(0x2f343e) }
    pub fn editor() -> Hsla { hex(0x282c33) }
    pub fn hover() -> Hsla { hex(0x363c46) }
    pub fn selected() -> Hsla { hex(0x454a56) }
    pub fn border() -> Hsla { hex(0x464b57) }
    pub fn divider() -> Hsla { hex(0x363c46) }
    pub fn text() -> Hsla { hex(0xdce0e5) }
    pub fn text2() -> Hsla { hex(0xc8ccd4) }
    pub fn muted() -> Hsla { hex(0xa9afbc) }
    pub fn faint() -> Hsla { hex(0x878a98) }
    pub fn accent() -> Hsla { hex(0x74ade8) }
    pub fn on_accent() -> Hsla { hex(0x1e2228) }
    pub fn green() -> Hsla { hex(0xa1c181) }
    pub fn green_bg() -> Hsla { hexa(0xa1c18126) }
    pub fn red() -> Hsla { hex(0xd07277) }
    pub fn red_text() -> Hsla { hex(0xe2989c) }
    pub fn red_bg() -> Hsla { hexa(0xd0727726) }
    pub fn yellow() -> Hsla { hex(0xdec184) }
    pub fn yellow_bg() -> Hsla { hexa(0xdec18426) }
    pub fn grey_bg() -> Hsla { hex(0x464b57) }
    pub fn folder() -> Hsla { hex(0xdec184) }
}

pub fn apply(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::update(cx, |t| {
    t.font_size = px(13.);
    t.mono_font_size = px(12.);
    t.radius = px(4.);
    t.radius_lg = px(6.);
    t.shadow = false;

    let c = &mut t.colors;
    c.background = Palette::editor();
    c.foreground = Palette::text();
    c.muted = Palette::hover();
    c.muted_foreground = Palette::muted();
    c.border = Palette::border();
    c.input = Palette::border();
    c.ring = Palette::accent();
    c.caret = Palette::text();
    c.selection = hexa(0x74ade840);
    c.link = Palette::accent();
    c.link_hover = hex(0xa5c8f0);
    c.link_active = Palette::accent();

    c.primary = Palette::accent();
    c.primary_hover = hex(0x8bbcef);
    c.primary_active = hex(0x5f9ddf);
    c.primary_foreground = Palette::on_accent();
    c.button_primary = Palette::accent();
    c.button_primary_hover = hex(0x8bbcef);
    c.button_primary_active = hex(0x5f9ddf);
    c.button_primary_foreground = Palette::on_accent();
    c.button_danger = Palette::red();
    c.button_danger_hover = hex(0xdb878b);
    c.button_danger_active = hex(0xc25e63);
    c.button_danger_foreground = Palette::on_accent();
    c.secondary = Palette::hover();
    c.secondary_hover = Palette::selected();
    c.secondary_active = hex(0x4f5563);
    c.secondary_foreground = Palette::text();
    c.accent = Palette::selected();
    c.accent_foreground = Palette::text();

    c.danger = Palette::red();
    c.danger_hover = hex(0xdb878b);
    c.danger_active = hex(0xc25e63);
    c.danger_foreground = Palette::on_accent();
    c.success = Palette::green();
    c.success_foreground = Palette::on_accent();
    c.warning = Palette::yellow();
    c.warning_foreground = Palette::on_accent();
    c.info = Palette::accent();
    c.info_foreground = Palette::on_accent();

    c.title_bar = Palette::chrome();
    c.title_bar_border = Palette::divider();
    c.status_bar = Palette::chrome();
    c.status_bar_border = Palette::border();
    c.sidebar = Palette::panel();
    c.sidebar_border = Palette::border();
    c.sidebar_foreground = Palette::text();
    c.sidebar_accent = Palette::selected();
    c.sidebar_accent_foreground = Palette::text();
    c.sidebar_primary = Palette::accent();
    c.sidebar_primary_foreground = Palette::on_accent();

    c.tab_bar = Palette::panel();
    c.tab = Palette::panel();
    c.tab_active = Palette::editor();
    c.tab_foreground = Palette::muted();
    c.tab_active_foreground = Palette::text();
    c.tab_bar_segmented = Palette::editor();

    c.table = Palette::editor();
    c.table_head = Palette::editor();
    c.table_head_foreground = Palette::muted();
    c.table_hover = Palette::hover();
    c.table_active = Palette::selected();
    c.table_active_border = Palette::accent();
    c.table_even = hex(0x2a2e36);
    c.table_row_border = hex(0x2f343e);

    c.list = Palette::editor();
    c.list_hover = Palette::hover();
    c.list_active = Palette::selected();
    c.list_active_border = Palette::accent();
    c.list_even = hex(0x2a2e36);
    c.list_head = Palette::panel();

    c.popover = Palette::panel();
    c.popover_foreground = Palette::text();
    c.switch = hex(0x545a66);
    c.window_border = Palette::border();
    });
}
