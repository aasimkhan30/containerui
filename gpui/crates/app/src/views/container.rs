//! One container in its own tab: Overview, Logs, Files, Env and Inspect.

use containerui_core::api;
use containerui_core::model::{ContainerDetails, ContainerState, ports_label};
use containerui_core::util::{MASK, format_size, full_time, is_secret_name, quote, relative_time};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::confirm::confirm;
use crate::nav::{ContainerTab, Nav, RunPrefill, Section};
use crate::state::AppState;
use crate::theme::Palette;
use crate::ui;
use crate::views::files::FilesView;
use crate::views::logs::LogsView;

const TABS: [(ContainerTab, &str); 5] = [
    (ContainerTab::Overview, "Overview"),
    (ContainerTab::Logs, "Logs"),
    (ContainerTab::Files, "Files"),
    (ContainerTab::Env, "Env"),
    (ContainerTab::Inspect, "Inspect"),
];

pub struct ContainerPage {
    state: Entity<AppState>,
    id: String,
    /// The name, kept for the tab after the container is deleted.
    name: String,
    tab: ContainerTab,
    details: Option<ContainerDetails>,
    error: Option<String>,
    /// The state the details were read in, to re-read them when it changes.
    seen_state: Option<(ContainerState, String)>,
    logs: Option<Entity<LogsView>>,
    files: Option<Entity<FilesView>>,
    show_secrets: bool,
    inspect_lines: Vec<SharedString>,
    inspect_scroll: UniformListScrollHandle,
    gone: bool,
    _load: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Nav> for ContainerPage {}

impl ContainerPage {
    pub fn new(state: Entity<AppState>, id: String, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = state.read(cx).container(&id).map(|c| c.name.clone()).unwrap_or_else(|| id[..12.min(id.len())].to_string());
        let subs = vec![cx.observe(&state, |this, _, cx| this.on_state(cx))];
        let mut this = Self {
            state,
            id,
            name,
            tab: ContainerTab::Overview,
            details: None,
            error: None,
            seen_state: None,
            logs: None,
            files: None,
            show_secrets: false,
            inspect_lines: vec![],
            inspect_scroll: UniformListScrollHandle::new(),
            gone: false,
            _load: None,
            _subs: subs,
        };
        this.on_state(cx);
        this
    }

    pub fn name(&self) -> String {
        self.name.clone()
    }

    pub fn show(&mut self, tab: ContainerTab, cx: &mut Context<Self>) {
        self.tab = tab;
        cx.notify();
    }

    fn on_state(&mut self, cx: &mut Context<Self>) {
        let s = self.state.read(cx);
        let Some(c) = s.container(&self.id) else {
            if s.loaded && s.is_running() && !self.gone {
                self.gone = true;
                cx.notify();
            }
            return;
        };
        self.gone = false;
        self.name = c.name.clone();
        let key = (c.state, c.status.clone());
        let restarted = matches!(&self.seen_state, Some((old, _)) if *old != ContainerState::Running) && c.state == ContainerState::Running;
        if self.seen_state.as_ref().map(|k| k.0) != Some(key.0) || self.details.is_none() {
            self.seen_state = Some(key);
            self.load(cx);
            if restarted
                && let Some(l) = &self.logs {
                    l.update(cx, |l, cx| l.start(cx));
                }
        }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(docker) = self.state.read(cx).hub.docker() else { return };
        let id = self.id.clone();
        self._load = Some(cx.spawn(async move |this, cx| {
            let r = containerui_core::run(async move { api::inspect_container(&docker, &id).await }).await;
            let _ = this.update(cx, |this, cx| {
                match r {
                    Ok(d) => {
                        this.inspect_lines = d.raw_json.lines().map(|l| SharedString::from(l.to_string())).collect();
                        this.details = Some(d);
                        this.error = None;
                    }
                    Err(e) => this.error = Some(e.to_string()),
                }
                cx.notify();
            });
        }));
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let c = s.container(&self.id).cloned();
        let project = c.as_ref().and_then(|c| c.compose_project().map(str::to_string));
        let running = c.as_ref().map(|c| c.is_running()).unwrap_or(false);
        let busy = s.busy.contains(&self.id);
        let id = self.id.clone();
        let name = self.name.clone();

        let crumb = |label: String, nav: Option<Nav>, i: usize, cx: &mut Context<Self>| {
            div()
                .id(("crumb", i))
                .text_color(Palette::muted())
                .when_some(nav, |d, nav| {
                    d.cursor_pointer().hover(|s| s.text_color(Palette::text())).on_click(cx.listener(move |_, _, _, cx| cx.emit(nav.clone())))
                })
                .child(label)
        };
        let sep = || ui::icon(IconName::ChevronRight).xsmall().text_color(Palette::faint());

        v_flex()
            .px(px(20.))
            .pt(px(12.))
            .gap(px(10.))
            .child(
                h_flex()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .child(crumb("Containers".into(), Some(Nav::Show(Section::Containers)), 0, cx))
                    .when_some(project, |d, p| d.child(sep()).child(crumb(p, None, 1, cx)))
                    .child(sep())
                    .child(div().text_color(Palette::text2()).child(self.name.clone())),
            )
            .child(
                h_flex()
                    .gap(px(10.))
                    .child(ui::dot(c.as_ref().map(|c| ui::state_color(c.state)).unwrap_or(Palette::faint()), 10.))
                    .child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child(self.name.clone()))
                    .when_some(c.clone(), |d, c| d.child(ui::chip(c.state_label(), c.state)))
                    .when(self.gone, |d| d.child(ui::tag("Deleted", Palette::grey_bg(), Palette::text2())))
                    .when_some(c.clone(), |d, c| {
                        let ports = ports_label(&c.ports);
                        d.child(ui::muted(if ports.is_empty() { c.status.clone() } else { format!("{} · {ports}", c.status) }).text_size(px(12.)))
                    })
                    .child(div().flex_1())
                    .when(!self.gone, |d| {
                        let (s1, s2, s3, s4, s5) = (self.state.clone(), self.state.clone(), self.state.clone(), self.state.clone(), self.state.clone());
                        let (i1, i2, i3, i4) = (id.clone(), id.clone(), id.clone(), id.clone());
                        d.child(
                            Button::new("toggle")
                                .outline()
                                .small()
                                .loading(busy)
                                .icon(ui::icon(if running { IconName::Square } else { IconName::Play }))
                                .label(if running { "Stop" } else { "Start" })
                                .on_click(move |_, _, cx| {
                                    s1.update(cx, |s, cx| if running { s.stop_container(&i1, cx) } else { s.start_container(&i1, cx) })
                                }),
                        )
                        .child(
                            Button::new("restart")
                                .outline()
                                .small()
                                .icon(ui::icon(IconName::RotateCw))
                                .label("Restart")
                                .disabled(busy)
                                .on_click(move |_, _, cx| s2.update(cx, |s, cx| s.restart_container(&i2, cx))),
                        )
                        .child(
                            Button::new("terminal")
                                .outline()
                                .small()
                                .icon(ui::icon(IconName::SquareTerminal))
                                .label("Terminal")
                                .disabled(!running)
                                .on_click(move |_, _, cx| s3.update(cx, |s, cx| s.open_terminal(&i3, cx))),
                        )
                        .child(
                            Button::new("delete")
                                .ghost()
                                .small()
                                .icon(ui::icon(IconName::Trash).text_color(Palette::red()))
                                .tooltip("Delete")
                                .accessibility_label(format!("Delete {name}"))
                                .on_click(move |_, w, cx| {
                                    let s = s5.clone();
                                    let id = i4.clone();
                                    confirm(&s4, format!("Delete {name}?"), "Its files are removed too. Volumes are kept.", "Delete", w, cx, move |_, cx| {
                                        s.update(cx, |s, cx| s.remove_container(&id, cx))
                                    });
                                }),
                        )
                    })
                    .when(self.gone, |d| {
                        let prefill = RunPrefill { image: self.details.as_ref().map(|d| d.image.clone()), name: Some(self.name.clone()) };
                        d.child(Button::new("run-again").primary().small().icon(ui::icon(IconName::Play)).label("Run again").on_click(cx.listener(
                            move |_, _, _, cx| cx.emit(Nav::Run(prefill.clone())),
                        )))
                    }),
            )
            .child(
                TabBar::new("ctabs")
                    .underline()
                    .selected_index(TABS.iter().position(|t| t.0 == self.tab).unwrap_or(0))
                    .children(TABS.iter().map(|(_, label)| Tab::new().label(*label)))
                    .on_click(cx.listener(|this, ix: &usize, _, cx| {
                        this.tab = TABS[*ix].0;
                        cx.notify();
                    })),
            )
    }

    fn render_overview(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(d) = &self.details else {
            return match &self.error {
                Some(e) => ui::empty("Couldn't read this container", Some(e.clone().into())).into_any_element(),
                None => ui::empty("Loading…", None).into_any_element(),
            };
        };
        let s = self.state.read(cx);
        let usage = s.usage.get(&self.id).cloned();
        let image_id = s.images.iter().find(|i| i.reference() == d.image || i.id == d.image).map(|i| i.id.clone());
        let time = |t: Option<chrono::DateTime<chrono::Utc>>| t.map(|t| format!("{} ({})", full_time(t), relative_time(t))).unwrap_or_else(|| "—".into());
        let mut rows: Vec<(&'static str, AnyElement)> = vec![
            ("Image", image_link(&d.image, image_id, cx)),
            ("Container ID", ui::mono_value(d.short_id().to_string(), cx)),
            ("Created", ui::text_value(time(d.created))),
        ];
        if d.state == ContainerState::Running {
            rows.push(("Started", ui::text_value(time(d.started_at))));
        } else if d.finished_at.is_some() {
            rows.push(("Finished", ui::text_value(time(d.finished_at))));
        }
        if let Some(code) = d.exit_code.filter(|_| d.state != ContainerState::Running) {
            rows.push(("Exit code", ui::text_value(code.to_string())));
        }
        if let Some(e) = d.error.clone().filter(|e| !e.is_empty()) {
            rows.push(("Error", div().text_color(Palette::red_text()).child(e).into_any_element()));
        }
        if let Some(h) = &d.health {
            rows.push(("Health", ui::text_value(h.clone())));
        }
        if let Some(c) = &d.command {
            rows.push(("Command", ui::mono_value(c.clone(), cx)));
        }
        if let Some(e) = &d.entrypoint {
            rows.push(("Entrypoint", ui::mono_value(e.clone(), cx)));
        }
        if let Some(w) = &d.working_dir {
            rows.push(("Working folder", ui::mono_value(w.clone(), cx)));
        }
        rows.push(("Restart policy", ui::text_value(d.restart_policy.clone().unwrap_or_else(|| "no".into()))));
        if let Some(p) = &d.platform {
            rows.push(("Platform", ui::text_value(p.clone())));
        }
        if let Some(u) = usage {
            rows.push(("CPU", ui::text_value(format!("{:.1}%", u.cpu_percent))));
            rows.push((
                "Memory",
                ui::text_value(if u.memory_limit > 0 {
                    format!("{} of {}", format_size(u.memory as i64), format_size(u.memory_limit as i64))
                } else {
                    format_size(u.memory as i64)
                }),
            ));
        }

        let ports = d.ports.iter().filter(|p| p.public.is_some()).cloned().collect::<Vec<_>>();
        let section = |title: &'static str| div().pt(px(18.)).pb(px(8.)).child(ui::caps(title));

        v_flex()
            .id("overview")
            .size_full()
            .overflow_y_scroll()
            .px(px(20.))
            .py(px(14.))
            .child(div().max_w(px(860.)).child(ui::details(rows, 130.)))
            .child(section("PORTS"))
            .when(d.ports.is_empty(), |el| el.child(ui::muted("No ports are published.")))
            .children(d.ports.iter().map(|p| {
                let link = p.public.map(|port| format!("http://localhost:{port}"));
                h_flex()
                    .gap(px(10.))
                    .py(px(3.))
                    .child(ui::mono(p.label(), cx).w(px(180.)))
                    .when_some(link, |el, url| {
                        let u = url.clone();
                        el.child(
                            div()
                                .id(SharedString::from(format!("open-{url}")))
                                .text_color(Palette::accent())
                                .cursor_pointer()
                                .hover(|s| s.underline())
                                .child(format!("Open {url}"))
                                .on_click(move |_, _, cx| cx.open_url(&u)),
                        )
                    })
            }))
            .when(ports.is_empty() && !d.ports.is_empty(), |el| el.child(ui::muted("Ports are exposed but not published to this computer.").text_size(px(12.))))
            .child(section("MOUNTS"))
            .when(d.mounts.is_empty(), |el| el.child(ui::muted("No volumes or folders are mounted.")))
            .children(d.mounts.iter().enumerate().map(|(i, m)| {
                let source = m.name.clone().unwrap_or_else(|| m.source.clone());
                let vol = (m.kind == "volume").then(|| m.name.clone()).flatten();
                h_flex()
                    .gap(px(10.))
                    .py(px(3.))
                    .child(div().w(px(70.)).text_color(Palette::muted()).child(m.kind.clone()))
                    .child(
                        div()
                            .id(("mount", i))
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_size(px(12.))
                            .max_w(px(360.))
                            .truncate()
                            .when_some(vol, |el, v| {
                                el.text_color(Palette::accent()).cursor_pointer().on_click(cx.listener(move |_, _, _, cx| cx.emit(Nav::ShowVolume(v.clone()))))
                            })
                            .child(source),
                    )
                    .child(ui::icon(IconName::ArrowRight).xsmall().text_color(Palette::faint()))
                    .child(ui::mono(m.destination.clone(), cx))
                    .when(!m.read_write, |el| el.child(ui::tag("read-only", Palette::grey_bg(), Palette::text2())))
            }))
            .child(section("NETWORKS"))
            .when(d.networks.is_empty(), |el| el.child(ui::muted("Not connected to a network.")))
            .children(d.networks.iter().enumerate().map(|(i, n)| {
                let name = n.network.clone();
                let id = self.state.read(cx).networks.iter().find(|x| x.name == name).map(|x| x.id.clone());
                h_flex()
                    .gap(px(10.))
                    .py(px(3.))
                    .child(
                        div()
                            .id(("net", i))
                            .w(px(180.))
                            .truncate()
                            .when_some(id, |el, id| {
                                el.text_color(Palette::accent()).cursor_pointer().on_click(cx.listener(move |_, _, _, cx| cx.emit(Nav::ShowNetwork(id.clone()))))
                            })
                            .child(n.network.clone()),
                    )
                    .child(ui::mono(n.ip.clone().unwrap_or_default(), cx).w(px(140.)))
                    .child(ui::mono(n.mac.clone().unwrap_or_default(), cx).text_color(Palette::muted()))
            }))
            .when(!d.labels.is_empty(), |el| {
                let mut labels: Vec<_> = d.labels.iter().collect();
                labels.sort();
                el.child(section("LABELS")).children(labels.into_iter().map(|(k, v)| {
                    h_flex()
                        .items_start()
                        .gap(px(10.))
                        .py(px(2.))
                        .child(ui::mono(k.clone(), cx).w(px(320.)).text_color(Palette::muted()).truncate())
                        .child(ui::mono(v.clone(), cx).flex_1().min_w_0())
                }))
            })
            .child(div().h(px(20.)))
            .into_any_element()
    }

    fn render_env(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(d) = &self.details else { return ui::empty("Loading…", None).into_any_element() };
        let show = self.show_secrets;
        let env = d.env.clone();
        let has_secrets = env.iter().any(|(k, _)| is_secret_name(k));
        let dotenv: String = env.iter().map(|(k, v)| format!("{k}={}\n", if v.contains(char::is_whitespace) { quote(v) } else { v.clone() })).collect();
        let mono = cx.theme().mono_font_family.clone();
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .px(px(20.))
                    .py(px(10.))
                    .gap(px(8.))
                    .child(ui::muted(format!("{} variables", env.len())).flex_1())
                    .when(has_secrets, |el| {
                        el.child(
                            Button::new("secrets")
                                .ghost()
                                .small()
                                .icon(ui::icon(if show { IconName::EyeOff } else { IconName::Eye }))
                                .label(if show { "Hide secrets" } else { "Show secrets" })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_secrets = !this.show_secrets;
                                    cx.notify();
                                })),
                        )
                    })
                    .child(Button::new("copy-env").outline().small().icon(ui::icon(IconName::Copy)).label("Copy as .env").on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(dotenv.clone()));
                    })),
            )
            .child(
                v_flex()
                    .id("env")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .mx(px(20.))
                    .mb(px(12.))
                    .border_1()
                    .border_color(Palette::divider())
                    .rounded(px(4.))
                    .children(env.into_iter().enumerate().map(|(i, (k, v))| {
                        let secret = is_secret_name(&k);
                        let value = if secret && !show { MASK.to_string() } else { v.clone() };
                        let copy = v.clone();
                        h_flex()
                            .id(("envrow", i))
                            .group("envrow")
                            .items_start()
                            .px(px(12.))
                            .py(px(5.))
                            .gap(px(12.))
                            .when(i > 0, |el| el.border_t_1().border_color(Palette::divider()))
                            .font_family(mono.clone())
                            .text_size(px(12.))
                            .child(div().w(px(280.)).flex_none().text_color(Palette::accent()).truncate().child(k.clone()))
                            .child(div().flex_1().min_w_0().text_color(Palette::text2()).child(value))
                            .child(
                                div().invisible().group_hover("envrow", |s| s.visible()).child(
                                    ui::icon_button(("copy-var", i), IconName::Copy, "Copy value").xsmall().on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                    }),
                                ),
                            )
                    })),
            )
            .into_any_element()
    }

    fn render_inspect(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.details.is_none() {
            return ui::empty("Loading…", None).into_any_element();
        }
        let json = self.details.as_ref().map(|d| d.raw_json.clone()).unwrap_or_default();
        let mono = cx.theme().mono_font_family.clone();
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .px(px(20.))
                    .py(px(10.))
                    .gap(px(8.))
                    .child(ui::muted("The engine's full description of this container.").flex_1())
                    .child(Button::new("copy-json").outline().small().icon(ui::icon(IconName::Copy)).label("Copy JSON").on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(json.clone()));
                    })),
            )
            .child(
                div().flex_1().min_h_0().mx(px(20.)).mb(px(12.)).border_1().border_color(Palette::divider()).rounded(px(4.)).bg(crate::theme::hex(0x21252b)).child(
                    uniform_list(
                        "inspect",
                        self.inspect_lines.len(),
                        cx.processor(move |this, range: std::ops::Range<usize>, _, _| {
                            range
                                .map(|ix| {
                                    h_flex()
                                        .px(px(10.))
                                        .h(px(18.))
                                        .font_family(mono.clone())
                                        .text_size(px(12.))
                                        .text_color(Palette::text2())
                                        .child(div().w(px(44.)).flex_none().text_color(Palette::faint()).child((ix + 1).to_string()))
                                        .child(div().whitespace_nowrap().child(this.inspect_lines[ix].clone()))
                                })
                                .collect()
                        }),
                    )
                    .track_scroll(&self.inspect_scroll)
                    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                    .size_full(),
                ),
            )
            .into_any_element()
    }
}

fn image_link(image: &str, id: Option<String>, cx: &mut Context<ContainerPage>) -> AnyElement {
    let text = image.to_string();
    match id {
        Some(id) => div()
            .id("image-link")
            .text_color(Palette::accent())
            .cursor_pointer()
            .hover(|s| s.underline())
            .child(text)
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Nav::ShowImage(id.clone()))))
            .into_any_element(),
        None => ui::text_value(text),
    }
}

impl Render for ContainerPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.tab {
            ContainerTab::Overview => self.render_overview(cx),
            ContainerTab::Logs => {
                if self.logs.is_none() {
                    let (state, id) = (self.state.clone(), self.id.clone());
                    self.logs = Some(cx.new(|cx| LogsView::new(state, id, window, cx)));
                }
                self.logs.clone().unwrap().into_any_element()
            }
            ContainerTab::Files => {
                if self.files.is_none() {
                    let (state, id) = (self.state.clone(), self.id.clone());
                    self.files = Some(cx.new(|cx| FilesView::new(state, id, window, cx)));
                }
                self.files.clone().unwrap().into_any_element()
            }
            ContainerTab::Env => self.render_env(cx),
            ContainerTab::Inspect => self.render_inspect(cx),
        };
        v_flex().size_full().bg(Palette::editor()).child(self.render_header(cx)).child(div().flex_1().min_h_0().pt(px(4.)).child(body))
    }
}
