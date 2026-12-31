//! A container's log, streamed live, with search, timestamps and follow.

use containerui_core::api;
use containerui_core::model::LogLine;
use futures::StreamExt;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::state::AppState;
use crate::theme::Palette;
use crate::ui;

/// The most lines kept; older ones are dropped.
const MAX_LINES: usize = 20_000;

pub struct LogsView {
    state: Entity<AppState>,
    id: String,
    lines: Vec<LogLine>,
    /// Indexes into `lines` that match the search.
    shown: Vec<usize>,
    list: ListState,
    search: Entity<InputState>,
    query: String,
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
    pub fn new(state: Entity<AppState>, id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search the log"));
        let list = ListState::new(0, ListAlignment::Top, px(400.));
        list.set_follow_mode(FollowMode::Tail);
        let subs = vec![
            cx.subscribe(&search, |this, s, ev: &InputEvent, cx| {
                if let InputEvent::Change = ev {
                    this.query = s.read(cx).value().trim().to_lowercase();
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
            id,
            lines: vec![],
            shown: vec![],
            list,
            search,
            query: String::new(),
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
        let Some(docker) = self.state.read(cx).hub.docker() else { return };
        self.lines.clear();
        self.shown.clear();
        self.list.reset(0);
        self.error = None;
        self.streaming = true;
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Result<Vec<LogLine>, String>>();
        let id = self.id.clone();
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
        self.query.is_empty() || l.text.to_lowercase().contains(&self.query)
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

    fn save(&mut self, cx: &mut Context<Self>) {
        let text = self.text();
        let name = self.state.read(cx).container(&self.id).map(|c| c.name.clone()).unwrap_or_else(|| "container".into());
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

impl Render for LogsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity().downgrade();
        let mono = cx.theme().mono_font_family.clone();
        let total = self.lines.len();
        let shown = self.shown.len();
        let follow = self.follow;
        let timestamps = self.timestamps;
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .px(px(16.))
                    .py(px(8.))
                    .gap(px(8.))
                    .child(div().w(px(300.)).child(Input::new(&self.search).small().aria_label("Search the log").prefix(ui::icon(IconName::Search).small()).cleanable(true)))
                    .child(ui::muted(if self.query.is_empty() { format!("{total} lines") } else { format!("{shown} of {total} lines") }).text_size(px(12.)))
                    .when(self.streaming, |d| d.child(h_flex().gap(px(4.)).text_size(px(12.)).text_color(Palette::green()).child(ui::dot(Palette::green(), 6.)).child("Live")))
                    .child(div().flex_1())
                    .child(
                        Button::new("ts")
                            .ghost()
                            .small()
                            .icon(ui::icon(IconName::Clock))
                            .label("Timestamps")
                            .toggled(timestamps)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.timestamps = !this.timestamps;
                                this.list.remeasure();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("follow")
                            .ghost()
                            .small()
                            .icon(ui::icon(IconName::ArrowDownToLine))
                            .label("Follow")
                            .toggled(follow)
                            .on_click(cx.listener(move |this, _, _, cx| this.set_follow(!follow, cx))),
                    )
                    .child(ui::icon_button("copy-log", IconName::Copy, "Copy the shown lines").on_click(cx.listener(|this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(this.text()));
                    })))
                    .child(ui::icon_button("save-log", IconName::Download, "Save to a file").on_click(cx.listener(|this, _, _, cx| this.save(cx))))
                    .child(ui::icon_button("reload-log", IconName::RefreshCw, "Read again").on_click(cx.listener(|this, _, _, cx| this.start(cx)))),
            )
            .when_some(self.error.clone(), |d, e| d.child(div().mx(px(16.)).mb(px(6.)).text_color(Palette::red_text()).child(e)))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .mx(px(16.))
                    .mb(px(12.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(Palette::divider())
                    .bg(hex_bg())
                    .when(total == 0, |d| {
                        d.child(ui::empty(if self.streaming { "Waiting for output…" } else { "The log is empty" }, None))
                    })
                    .when(total > 0, |d| {
                        d.child(
                            list(self.list.clone(), move |ix, _, cx| {
                                let Some(v) = view.upgrade() else { return div().into_any_element() };
                                let v = v.read(cx);
                                let Some(l) = v.shown.get(ix).and_then(|&i| v.lines.get(i)) else { return div().into_any_element() };
                                h_flex()
                                    .w_full()
                                    .items_start()
                                    .px(px(10.))
                                    .py(px(1.))
                                    .gap(px(12.))
                                    .font_family(mono.clone())
                                    .text_size(px(12.))
                                    // Many programs log everything to stderr, so it gets a quiet marker rather than red text.
                                    .border_l_2()
                                    .border_color(if l.stderr { Palette::red().opacity(0.6) } else { gpui_kit::transparent_black() })
                                    .when(v.timestamps, |d| {
                                        d.child(
                                            div().flex_none().text_color(Palette::faint()).child(
                                                l.timestamp.map(|t| t.with_timezone(&chrono::Local).format("%m-%d %H:%M:%S%.3f").to_string()).unwrap_or_default(),
                                            ),
                                        )
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_color(Palette::text2())
                                            .whitespace_normal()
                                            .child(l.text.clone()),
                                    )
                                    .into_any_element()
                            })
                            .size_full(),
                        )
                    }),
            )
    }
}

fn hex_bg() -> Hsla {
    Palette::code()
}
