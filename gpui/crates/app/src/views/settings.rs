//! Settings, with a search. Engines are set up on their own page.

use containerui_core::settings::{Appearance, Settings};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::nav::Nav;
use crate::search::{marked, matches, words};
use crate::state::AppState;
use crate::ui;

/// A setting: what it is called, what it does when the name doesn't say, and other words for it.
struct Entry {
    id: &'static str,
    title: &'static str,
    detail: &'static str,
    keywords: &'static str,
}

const fn entry(id: &'static str, title: &'static str, detail: &'static str, keywords: &'static str) -> Entry {
    Entry { id, title, detail, keywords }
}

/// The settings on this page, by group, in the order shown.
const GROUPS: &[(&str, &[Entry])] = &[
    (
        "General",
        &[
            entry("theme", "Theme", "", "appearance, colors, dark, light, system"),
            entry("login", "Open when I sign in", "", "startup, launch, boot, login, autostart"),
            entry("close-to-tray", "Keep running when I close the window", "Quit from the icon in the tray.", "tray, background, hide, minimize, exit"),
            entry("check-updates", "Check for engine updates", "", "version, upgrade, new, docker, podman"),
            entry("suggest-images", "Suggest images from Docker Hub", "Sends what you type in the Image box to Docker Hub.", "autocomplete, search, registry, privacy, online"),
        ],
    ),
    (
        "Containers",
        &[
            entry("confirm", "Ask before deleting", "", "confirm, remove, warn, prompt, restart"),
            entry("notify-exit", "Tell me when a container stops unexpectedly", "", "notification, alert, crash, exit, error"),
            entry("timestamps", "Show times in logs", "", "timestamps, date, clock"),
            entry("shells", "Terminal shells", "Uses the first one the container has.", "bash, sh, zsh, console, exec, command line"),
        ],
    ),
];

/// What each engine has of its own, found here too so a search doesn't come up empty.
const ENGINE_SETUP: &[Entry] = &[
    entry("", "Start with ContainerUI", "", "autostart, startup, boot, launch"),
    entry("", "Use for new containers", "", "default, run"),
    entry("", "WSL distro or machine", "", "ubuntu, linux, podman, colima, virtual"),
    entry("", "Address", "", "endpoint, socket, host, url, pipe, tcp"),
    entry("", "Command-line tool", "", "cli, path, docker, podman"),
];

/// Whether a setting answers a search, and the word that made it when nothing shown does.
fn answers(e: &Entry, words: &[String]) -> Option<Option<&'static str>> {
    let shown = format!("{} {}", e.title, e.detail);
    if matches(words, &shown) {
        return Some(None);
    }
    if !matches(words, &format!("{shown} {}", e.keywords)) {
        return None;
    }
    let related = words.iter().filter(|w| !matches(std::slice::from_ref(w), &shown)).find_map(|w| e.keywords.split(", ").find(|k| k.contains(w.as_str())));
    Some(related)
}

pub struct SettingsPage {
    state: Entity<AppState>,
    search: Entity<InputState>,
    shells: Entity<InputState>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Nav> for SettingsPage {}

impl SettingsPage {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let shells = state.read(cx).settings.shells.clone();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        let shells = cx.new(|cx| InputState::new(window, cx).placeholder("bash, sh").default_value(shells));
        let subs = vec![
            cx.observe(&state, |_, _, cx| cx.notify()),
            cx.subscribe(&search, |_, _, ev: &InputEvent, cx| {
                if let InputEvent::Change = ev {
                    cx.notify();
                }
            }),
            cx.subscribe(&shells, |this, shells, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    let shells = shells.read(cx).value().trim().to_string();
                    this.change(cx, |s| s.shells = if shells.is_empty() { "bash, sh".into() } else { shells });
                }
            }),
        ];
        Self { state, search, shells, _subs: subs }
    }

    pub fn focus_find(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.focus(window, cx));
    }

    fn change(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Settings)) {
        let mut s = self.state.read(cx).settings.clone();
        f(&mut s);
        if s != self.state.read(cx).settings {
            self.state.update(cx, |st, cx| st.save_settings(s, cx));
        }
    }

    fn control(&self, e: &Entry, cx: &mut Context<Self>) -> AnyElement {
        let s = self.state.read(cx).settings.clone();
        let toggle = |on: bool, set: fn(&mut Settings, bool)| {
            Switch::new(e.id)
                .checked(on)
                .accessibility_label(e.title)
                .on_click(cx.listener(move |this, v: &bool, _, cx| {
                    let v = *v;
                    this.change(cx, |s| set(s, v));
                }))
                .into_any_element()
        };
        match e.id {
            "login" => toggle(s.launch_at_login, |s, v| s.launch_at_login = v),
            "close-to-tray" => toggle(s.close_to_tray, |s, v| s.close_to_tray = v),
            "check-updates" => toggle(s.check_updates, |s, v| s.check_updates = v),
            "suggest-images" => toggle(s.suggest_images, |s, v| s.suggest_images = v),
            "confirm" => toggle(s.confirm_destructive, |s, v| s.confirm_destructive = v),
            "notify-exit" => toggle(s.notify_on_exit, |s, v| s.notify_on_exit = v),
            "timestamps" => toggle(s.show_timestamps, |s, v| s.show_timestamps = v),
            "shells" => div().w(px(200.)).child(Input::new(&self.shells).aria_label(e.title)).into_any_element(),
            _ => {
                let view = cx.entity().downgrade();
                let options = [(Appearance::System, "System".into()), (Appearance::Light, "Light".into()), (Appearance::Dark, "Dark".into())];
                ui::choice("theme", options, &s.appearance, false, move |a, _, cx| {
                    let _ = view.update(cx, |this, cx| this.change(cx, |s| s.appearance = a));
                })
                .into_any_element()
            }
        }
    }
}

/// One setting: its name, a line about it, and its control.
fn row(e: &Entry, related: Option<&'static str>, words: &[String], control: Option<AnyElement>) -> Div {
    h_flex()
        .flex_none()
        .min_h(px(52.))
        .py(px(8.))
        .gap(px(16.))
        .border_b_1()
        .border_color(crate::theme::Palette::divider())
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(div().child(marked(e.title, words)))
                .when(!e.detail.is_empty(), |d| d.child(ui::hint(marked(e.detail, words))))
                .when_some(related, |d, word| d.child(ui::hint(marked(format!("Related: {word}"), words)))),
        )
        .children(control)
}

impl Render for SettingsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let words = words(&self.search.read(cx).value());
        let searching = !words.is_empty();
        let tray = self.state.read(cx).tray;
        let mut body = v_flex().flex_none();
        let mut any = false;
        for (title, entries) in GROUPS {
            let found: Vec<_> = entries
                .iter()
                // Only where there is a tray icon to keep running in.
                .filter(|e| e.id != "close-to-tray" || tray)
                .filter_map(|e| answers(e, &words).map(|related| (e, related)))
                .collect();
            if found.is_empty() {
                continue;
            }
            body = body.child(ui::group_title(*title).when(any, |d| d.mt(px(14.))));
            any = true;
            for (e, related) in found {
                let control = self.control(e, cx);
                body = body.child(row(e, related, &words, Some(control)));
            }
        }
        if searching {
            let found: Vec<_> = ENGINE_SETUP.iter().filter_map(|e| answers(e, &words).map(|related| (e, related))).collect();
            if !found.is_empty() {
                body = body.child(ui::group_title("Set up for each engine").when(any, |d| d.mt(px(14.))));
                any = true;
                for (ix, (e, related)) in found.into_iter().enumerate() {
                    let open = ui::link(("engine-setup", ix), "Engines").on_click(cx.listener(|_, _, _, cx| cx.emit(Nav::Engines(None))));
                    body = body.child(row(e, related, &words, Some(open.into_any_element())));
                }
            }
        }
        ui::page("settings-page").child(
            v_flex()
                .flex_none()
                .max_w(px(680.))
                .child(
                    h_flex()
                        .pb(px(10.))
                        .child(ui::title("Settings").flex_1())
                        .child(div().w(px(220.)).child(Input::new(&self.search).aria_label("Search settings").cleanable(true))),
                )
                .child(body)
                .when(!any, |d| d.child(div().pt(px(20.)).child(ui::muted("No settings match."))))
                .when(!searching, |d| {
                    d.child(
                        h_flex()
                            .pt(px(20.))
                            .gap(px(4.))
                            .child(ui::muted("Each engine has its own setup on the"))
                            .child(ui::link("to-engines", "Engines").on_click(cx.listener(|_, _, _, cx| cx.emit(Nav::Engines(None)))))
                            .child(ui::muted("page.")),
                    )
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{GROUPS, answers, words};

    fn found(query: &str) -> Vec<(&'static str, Option<&'static str>)> {
        let words = words(query);
        GROUPS.iter().flat_map(|(_, entries)| entries.iter()).filter_map(|e| answers(e, &words).map(|r| (e.id, r))).collect()
    }

    #[test]
    fn a_match_in_what_is_shown_needs_no_reason() {
        assert_eq!(found("theme"), [("theme", None)]);
        assert_eq!(found("docker hub"), [("suggest-images", None)]);
    }

    #[test]
    fn a_match_in_another_word_says_which() {
        assert_eq!(found("dark"), [("theme", Some("dark"))]);
        assert_eq!(found("crash"), [("notify-exit", Some("crash"))]);
        assert_eq!(found("logs date"), [("timestamps", Some("date"))]);
    }

    #[test]
    fn every_word_has_to_match() {
        assert!(found("dark purple").is_empty());
        assert_eq!(found("").len(), GROUPS.iter().map(|(_, e)| e.len()).sum::<usize>());
    }
}
