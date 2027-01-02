//! A container's log, streamed live, with a find box and a menu for everything else.

use containerui_core::api;
use containerui_core::model::{Key, LogLine};
use futures::StreamExt;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::search::{marked, matches, words};
use crate::state::AppState;
use crate::theme::Palette;
use crate::ui;

/// The most lines kept; older ones are dropped.
const MAX_LINES: usize = 20_000;

pub struct LogsView {
    state: Entity<AppState>,
    key: Key,
    lines: Vec<LogLine>,
    /// Indexes into `lines` that match the search.
    shown: Vec<usize>,
    list: ListState,
    search: Entity<InputState>,
    /// The words being searched for.
    query: Vec<String>,
    follow: bool,
    timestamps: bool,
    streaming: bool,
    /// Lines arrived while the window couldn't be seen, and aren't drawn yet.
    stale: bool,
    error: Option<String>,
    reader: Option<tokio::task::JoinHandle<()>>,
    _task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl LogsView {
    pub fn new(state: Entity<AppState>, key: Key, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find in the log"));
        let list = ListState::new(0, ListAlignment::Top, px(400.));
        list.set_follow_mode(FollowMode::Tail);
        let subs = vec![
            cx.subscribe(&search, |this, s, ev: &InputEvent, cx| {
                if let InputEvent::Change = ev {
                    this.query = words(&s.read(cx).value());
                    this.refilter();
                    cx.notify();
                }
            }),
            cx.observe(&state, |this, state, cx| {
                if this.stale && state.read(cx).on_screen() {
                    this.stale = false;
                    cx.notify();
                }
            }),
        ];
        let timestamps = state.read(cx).settings.show_timestamps;
        let mut this = Self {
            state,
            key,
            lines: vec![],
            shown: vec![],
            list,
            search,
            query: vec![],
            follow: true,
            timestamps,
            streaming: false,
            stale: false,
            error: None,
            reader: None,
            _task: None,
            _subs: subs,
        };
        this.start(cx);
        this
    }

    /// (Re)reads the log from the last 2,000 lines and keeps following it.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        if let Some(r) = self.reader.take() {
            r.abort();
        }
        let Some(docker) = self.state.read(cx).hub.docker(&self.key.engine) else { return };
        self.lines.clear();
        self.shown.clear();
        self.list.reset(0);
        self.error = None;
        self.streaming = true;
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Result<Vec<LogLine>, String>>();
        let id = self.key.id.clone();
        self.reader = Some(containerui_core::spawn(async move {
            let stream = api::logs(&docker, &id, true, Some(2000));
            let mut chunks = std::pin::pin!(stream.ready_chunks(512));
            while let Some(batch) = chunks.next().await {
                let mut lines = Vec::with_capacity(batch.len());
                for r in batch {
                    match r {
                        Ok(l) => lines.push(l),
                        Err(e) => {
                            let _ = tx.unbounded_send(Err(e.to_string()));
                            return;
                        }
                    }
                }
                if tx.unbounded_send(Ok(lines)).is_err() {
                    return;
                }
            }
        }));
        self._task = Some(cx.spawn(async move |this, cx| {
            while let Some(msg) = rx.next().await {
                let ok = this.update(cx, |this, cx| {
                    match msg {
                        Ok(lines) => this.append(lines),
                        Err(e) => this.error = Some(e),
                    }
                    if this.state.read(cx).on_screen() {
                        cx.notify();
                    } else {
                        this.stale = true;
                    }
                });
                if ok.is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.streaming = false;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn matches(&self, l: &LogLine) -> bool {
        matches(&self.query, &l.text)
    }

    fn append(&mut self, lines: Vec<LogLine>) {
        let start = self.lines.len();
        self.lines.extend(lines);
        if self.lines.len() > MAX_LINES {
            let drop = self.lines.len() - MAX_LINES;
            self.lines.drain(..drop);
            self.refilter();
            return;
        }
        let before = self.shown.len();
        for ix in start..self.lines.len() {
            if self.matches(&self.lines[ix]) {
                self.shown.push(ix);
            }
        }
        self.list.splice(before..before, self.shown.len() - before);
    }

    fn refilter(&mut self) {
        self.shown = (0..self.lines.len()).filter(|&ix| self.matches(&self.lines[ix])).collect();
        self.list.reset(self.shown.len());
        if self.follow {
            self.list.set_follow_mode(FollowMode::Tail);
        }
    }

    fn set_follow(&mut self, follow: bool, cx: &mut Context<Self>) {
        self.follow = follow;
        self.list.set_follow_mode(if follow { FollowMode::Tail } else { FollowMode::Normal });
        if follow {
            self.list.scroll_to_end();
        }
        cx.notify();
    }

    fn text(&self) -> String {
        let mut out = String::new();
        for &ix in &self.shown {
            let l = &self.lines[ix];
            if self.timestamps
                && let Some(t) = l.timestamp {
                    out.push_str(&t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S%.3f ").to_string());
                }
            out.push_str(&l.text);
            out.push('\n');
        }
        out
    }

    pub fn focus_find(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.focus(window, cx));
    }

    /// The find box and the menu, which the container's page puts beside its tabs.
    pub fn tools(&self, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity().downgrade();
        let (times, follow) = (self.timestamps, self.follow);
        h_flex()
            .flex_none()
            .gap(px(8.))
            .when(!self.query.is_empty(), |d| {
                d.child(ui::hint(match self.shown.len() {
                    1 => "1 line".to_string(),
                    n => format!("{n} lines"),
                }))
            })
            .child(div().w(px(220.)).child(Input::new(&self.search).aria_label("Find in the log").cleanable(true)))
            .child(
                Button::new("log-more").ghost().icon(ui::icon(IconName::Ellipsis)).tooltip("Log options").accessibility_label("Log options").dropdown_menu(
                    move |menu: PopupMenu, _, _| {
                        let act = |f: fn(&mut Self, &mut Context<Self>)| {
                            let view = view.clone();
                            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                                let _ = view.update(cx, f);
                            }
                        };
                        menu.item(PopupMenuItem::new("Show times").checked(times).on_click(act(|this, cx| {
                            this.timestamps = !this.timestamps;
                            this.list.remeasure();
                            cx.notify();
                        })))
                        .item(PopupMenuItem::new("Follow new lines").checked(follow).on_click(act(|this, cx| this.set_follow(!this.follow, cx))))
                        .separator()
                        .item(PopupMenuItem::new("Copy").icon(ui::icon(IconName::Copy)).on_click(act(|this, cx| cx.write_to_clipboard(ClipboardItem::new_string(this.text())))))
                        .item(PopupMenuItem::new("Save to a file").icon(ui::icon(IconName::Download)).on_click(act(|this, cx| this.save(cx))))
                        .item(PopupMenuItem::new("Read again").icon(ui::icon(IconName::RefreshCw)).on_click(act(|this, cx| this.start(cx))))
                    },
                ),
            )
            .into_any_element()
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let text = self.text();
        let name = self.state.read(cx).container(&self.key).map(|c| c.name.clone()).unwrap_or_else(|| "container".into());
        let dir = dirs::download_dir().or_else(dirs::home_dir).unwrap_or_default();
        let rx = cx.prompt_for_new_path(&dir, Some(&format!("{name}.log")));
        let state = self.state.clone();
        cx.spawn(async move |_, cx| {
            let Ok(Ok(Some(path))) = rx.await else { return };
            let r = std::fs::write(&path, text);
            state.update(cx, |s, cx| match r {
                Ok(()) => s.notify(crate::state::Tone::Success, format!("Saved the log to {}.", path.display()), cx),
                Err(e) => s.notify(crate::state::Tone::Error, format!("Couldn't save the log: {e}"), cx),
            });
        })
        .detach();
    }
}

impl Drop for LogsView {
    fn drop(&mut self) {
        if let Some(r) = self.reader.take() {
            r.abort();
        }
    }
}

/// When a line was written: the time today, and the date as well before that.
fn time(t: chrono::DateTime<chrono::Utc>) -> String {
    let t = t.with_timezone(&chrono::Local);
    let today = t.date_naive() == chrono::Local::now().date_naive();
    t.format(if today { "%H:%M:%S" } else { "%b %d %H:%M:%S" }).to_string()
}

impl Render for LogsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity().downgrade();
        let mono = cx.theme().mono_font_family.clone();
        let nothing = if self.lines.is_empty() {
            Some(if self.streaming { "No output yet" } else { "The log is empty" })
        } else {
            self.shown.is_empty().then_some("No lines match")
        };
        v_flex()
            .size_full()
            .when_some(self.error.clone(), |d, e| d.child(div().flex_none().px(px(32.)).pt(px(8.)).text_color(Palette::red_text()).child(e)))
            .child(div().flex_1().min_h_0().map(|d| match nothing {
                Some(text) => d.child(ui::empty(text, None)),
                None => d.child(
                    list(self.list.clone(), move |ix, _, cx| {
                        let Some(v) = view.upgrade() else { return div().into_any_element() };
                        let v = v.read(cx);
                        let Some(l) = v.shown.get(ix).and_then(|&i| v.lines.get(i)) else { return div().into_any_element() };
                        h_flex()
                            .w_full()
                            .items_start()
                            .pl(px(30.))
                            .pr(px(32.))
                            .py(px(2.))
                            .gap(px(20.))
                            .font_family(mono.clone())
                            .text_size(px(13.))
                            .line_height(px(20.))
                            // Many programs log everything to stderr, so it gets a quiet marker rather than red text.
                            .border_l_2()
                            .border_color(if l.stderr { Palette::red().opacity(0.6) } else { gpui_kit::transparent_black() })
                            .when(v.timestamps, |d| d.child(div().flex_none().text_color(Palette::faint()).child(l.timestamp.map(time).unwrap_or_default())))
                            .child(div().flex_1().min_w_0().text_color(Palette::text2()).whitespace_normal().child(marked(l.text.clone(), &v.query)))
                            .into_any_element()
                    })
                    .size_full()
                    .pt(px(12.))
                    .pb(px(16.)),
                ),
            }))
    }
}
