//! Settings: general behaviour and the terminal. Engines are set up on their own pages.

use std::time::Duration;

use containerui_core::settings::{Appearance, Settings};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::nav::Nav;
use crate::state::AppState;
use crate::theme::Palette;
use crate::ui;

/// A setting the search can find: what it is called, what it does, and other words for it.
pub struct Entry {
    pub id: &'static str,
    pub title: &'static str,
    pub detail: &'static str,
    pub keywords: &'static str,
}

/// Every setting on the page, in the order shown.
pub const ENTRIES: &[Entry] = &[
    Entry { id: "theme", title: "Theme", detail: "Light, dark, or the same as this computer.", keywords: "appearance colour color dark light mode system" },
    Entry {
        id: "start-engine",
        title: "Start the engine when ContainerUI opens",
        detail: "If the default engine isn't running, start it.",
        keywords: "auto start startup launch engine boot docker",
    },
    Entry { id: "login", title: "Open at sign-in", detail: "Start ContainerUI when you sign in to this computer.", keywords: "autostart auto start startup login logon boot launch windows" },
    Entry {
        id: "close-to-tray",
        title: "Keep running in the tray",
        detail: "Closing the window leaves ContainerUI in the tray. Quit from the tray icon's menu.",
        keywords: "tray notification area system tray indicator close hide background minimize quit",
    },
    Entry {
        id: "confirm",
        title: "Ask before deleting",
        detail: "Confirm before deleting containers, images, volumes and networks.",
        keywords: "confirm confirmation delete remove prompt safety warn",
    },
    Entry {
        id: "notify-exit",
        title: "Tell me when a container stops unexpectedly",
        detail: "Shows a system notification when a container exits with an error.",
        keywords: "notification notify alert exit crash stop",
    },
    Entry { id: "timestamps", title: "Show timestamps in logs", detail: "New log tabs start with timestamps shown.", keywords: "time date logs" },
    Entry { id: "shells", title: "Shells to try", detail: "Opening a shell in a running container.", keywords: "terminal shell bash sh zsh exec console" },
];

/// How well `text` answers `query`, or `None` when it doesn't. Every word of the query has to be
/// found; a match at the start of the title counts most, then the start of a word, then anywhere.
pub fn score(query: &str, title: &str, rest: &str) -> Option<u32> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    let title = title.to_lowercase();
    let all = format!("{title} {}", rest.to_lowercase());
    let starts_word = |hay: &str, w: &str| hay.split(|c: char| !c.is_alphanumeric()).any(|word| word.starts_with(w));
    let mut total = 0;
    for w in q.split_whitespace() {
        total += if starts_word(&title, w) {
            30
        } else if title.contains(w) {
            20
        } else if starts_word(&all, w) {
            10
        } else if all.contains(w) {
            4
        } else {
            return None;
        };
    }
    if title.starts_with(&q) {
        total += 50;
    }
    Some(total)
}

/// The page's rows, in order: each is one item of the scroll list, so it can be scrolled to.
const ROWS: [&str; 10] = ["general", "theme", "start-engine", "login", "close-to-tray", "confirm", "notify-exit", "timestamps", "terminal", "shells"];

pub struct SettingsView {
    state: Entity<AppState>,
    shells: Entity<InputState>,
    scroll: ScrollHandle,
    /// The row a search just jumped to, lit for a moment.
    highlight: Option<&'static str>,
    _clear: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Nav> for SettingsView {}

impl SettingsView {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = state.read(cx).settings.clone();
        let mut subs = vec![cx.observe(&state, |_, _, cx| cx.notify())];
        let shells = cx.new(|cx| InputState::new(window, cx).placeholder("bash, sh").default_value(settings.shells.clone()));
        subs.push(cx.subscribe(&shells, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                this.save_inputs(cx);
            }
        }));
        Self { state, shells, scroll: ScrollHandle::new(), highlight: None, _clear: None, _subs: subs }
    }

    /// Scrolls a section or a setting into view.
    pub fn scroll_to(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(ix) = ROWS.iter().position(|r| *r == id) {
            self.scroll.scroll_to_item(ix);
            cx.notify();
        }
    }

    /// Scrolls to a setting and lights it up for a moment, so the eye finds it.
    pub fn reveal(&mut self, id: &str, cx: &mut Context<Self>) {
        self.scroll_to(id, cx);
        self.highlight = ROWS.iter().find(|r| **r == id).copied();
        self._clear = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1600)).await;
            let _ = this.update(cx, |this, cx| {
                this.highlight = None;
                cx.notify();
            });
        }));
    }

    fn update(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Settings)) {
        let mut s = self.state.read(cx).settings.clone();
        let before = s.clone();
        f(&mut s);
        if s != before {
            self.state.update(cx, |st, cx| st.save_settings(s, cx));
        }
    }

    fn save_inputs(&mut self, cx: &mut Context<Self>) {
        let shells = self.shells.read(cx).value().trim().to_string();
        self.update(cx, move |s| {
            s.shells = if shells.is_empty() { "bash, sh".into() } else { shells };
        });
    }

    /// One row of the page, with room around it for the highlight.
    fn row(&self, id: &'static str, content: impl IntoElement) -> Div {
        let lit = self.highlight == Some(id);
        div().max_w(px(776.)).pl(px(16.)).child(
            div().px(px(8.)).rounded(px(6.)).when(lit, |d| d.bg(Palette::accent().opacity(0.14))).child(content),
        )
    }

    fn setting(entry: &'static str, control: impl IntoElement) -> impl IntoElement {
        let e = ENTRIES.iter().find(|e| e.id == entry).expect("every row has an entry");
        h_flex()
            .gap(px(16.))
            .py(px(10.))
            .border_b_1()
            .border_color(Palette::divider())
            .child(v_flex().flex_1().gap(px(2.)).child(div().child(e.title)).child(ui::muted(e.detail).text_size(px(12.))))
            .child(control)
    }

    fn toggle(&self, id: &'static str, on: bool, cx: &mut Context<Self>, set: fn(&mut Settings, bool)) -> impl IntoElement {
        let label = ENTRIES.iter().find(|e| e.id == id).map(|e| e.title).unwrap_or(id);
        Self::setting(
            id,
            Switch::new(id).checked(on).accessibility_label(label).on_click(cx.listener(move |this, v: &bool, _, cx| {
                let v = *v;
                this.update(cx, |s| set(s, v));
            })),
        )
    }

    fn heading(title: &'static str, detail: &'static str) -> impl IntoElement {
        v_flex().pt(px(24.)).pb(px(6.)).gap(px(2.)).child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(title)).child(ui::muted(detail).text_size(px(12.)))
    }
}

fn field(label: &'static str, input: AnyElement) -> impl IntoElement {
    h_flex().gap(px(12.)).child(div().w(px(140.)).flex_none().text_color(Palette::muted()).child(label)).child(div().flex_1().child(input))
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx).settings.clone();
        let tray = self.state.read(cx).tray;
        let path = Settings::path().display().to_string();
        let view = cx.entity().downgrade();
        let theme = ui::segmented(
            "appearance",
            &[(Appearance::System, "System"), (Appearance::Light, "Light"), (Appearance::Dark, "Dark")],
            s.appearance,
            move |a, _, cx| {
                let _ = view.update(cx, |this, cx| this.update(cx, |s| s.appearance = a));
            },
        );
        div().size_full().bg(Palette::editor()).child(
            v_flex()
                .id("settings")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .pb(px(24.))
                .child(self.row("general", Self::heading("General", "How ContainerUI looks and behaves.")))
                .child(self.row("theme", Self::setting("theme", theme)))
                .child(self.row("start-engine", self.toggle("start-engine", s.start_engine, cx, |s, v| s.start_engine = v)))
                .child(self.row("login", self.toggle("login", s.launch_at_login, cx, |s, v| s.launch_at_login = v)))
                // Only where there is a tray icon to keep running in. The empty row keeps the others' places.
                .child(if tray {
                    self.row("close-to-tray", self.toggle("close-to-tray", s.close_to_tray, cx, |s, v| s.close_to_tray = v)).into_any_element()
                } else {
                    div().into_any_element()
                })
                .child(self.row("confirm", self.toggle("confirm", s.confirm_destructive, cx, |s, v| s.confirm_destructive = v)))
                .child(self.row("notify-exit", self.toggle("notify-exit", s.notify_on_exit, cx, |s, v| s.notify_on_exit = v)))
                .child(self.row("timestamps", self.toggle("timestamps", s.show_timestamps, cx, |s, v| s.show_timestamps = v)))
                .child(self.row("terminal", Self::heading("Terminal", "Opening a shell in a running container.")))
                .child(self.row(
                    "shells",
                    v_flex()
                        .py(px(6.))
                        .child(field("Shells to try", Input::new(&self.shells).small().into_any_element()))
                        .child(ui::muted("Tried in order, separated by commas. The first one the container has is used.").text_size(px(12.)).pt(px(6.))),
                ))
                .child(
                    h_flex()
                        .pl(px(24.))
                        .pt(px(24.))
                        .gap(px(8.))
                        .text_size(px(12.))
                        .text_color(Palette::faint())
                        .child(ui::icon(IconName::FileCog).xsmall())
                        .child(format!("Saved in {path}")),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::score;

    #[test]
    fn every_word_has_to_match() {
        assert!(score("dark", "Theme", "appearance dark light").is_some());
        assert!(score("dark mode", "Theme", "appearance dark light mode").is_some());
        assert!(score("dark purple", "Theme", "appearance dark light").is_none());
    }

    #[test]
    fn title_matches_rank_first() {
        let title = score("time", "Show timestamps in logs", "").unwrap();
        let keyword = score("time", "Other", "time").unwrap();
        assert!(title > keyword);
        assert!(score("open at", "Open at sign-in", "").unwrap() > score("sign", "Open at sign-in", "").unwrap());
    }
}
