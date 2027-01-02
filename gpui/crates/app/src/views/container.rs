//! One container's page: its log, its files and its details.

use std::rc::Rc;

use containerui_core::api;
use containerui_core::model::{Container, ContainerDetails, ContainerState, Key};
use containerui_core::util::{MASK, format_size, full_time, is_secret_name, quote, relative_time, short_image};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::nav::{ContainerTab, Nav, Navigate, RunPrefill, Section};
use crate::state::AppState;
use crate::theme::Palette;
use crate::ui;
use crate::views::containers::container_menu;
use crate::views::files::FilesView;
use crate::views::logs::LogsView;

const TABS: [(ContainerTab, &str); 3] = [(ContainerTab::Logs, "Logs"), (ContainerTab::Files, "Files"), (ContainerTab::Details, "Details")];

pub struct ContainerPage {
    state: Entity<AppState>,
    key: Key,
    /// The name, kept for when the container is deleted.
    name: String,
    tab: ContainerTab,
    details: Option<ContainerDetails>,
    error: Option<String>,
    /// The state the details were read in, to read them again when it changes.
    seen: Option<ContainerState>,
    logs: Option<Entity<LogsView>>,
    files: Option<Entity<FilesView>>,
    show_secrets: bool,
    /// The engine's full description is open.
    show_json: bool,
    json: Vec<SharedString>,
    json_scroll: UniformListScrollHandle,
    _load: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Nav> for ContainerPage {}

impl ContainerPage {
    pub fn new(state: Entity<AppState>, key: Key, tab: ContainerTab, cx: &mut Context<Self>) -> Self {
        let name = state.read(cx).container(&key).map(|c| c.name.clone()).unwrap_or_else(|| key.id.chars().take(12).collect());
        let subs = vec![
            cx.observe(&state, |this, _, cx| this.on_state(cx)),
            cx.on_release(|this, cx| {
                let key = this.key.clone();
                this.state.update(cx, |s, _| s.watch_usage(&key, false));
            }),
        ];
        let mut this = Self {
            state,
            key,
            name,
            tab: ContainerTab::Logs,
            details: None,
            error: None,
            seen: None,
            logs: None,
            files: None,
            show_secrets: false,
            show_json: false,
            json: vec![],
            json_scroll: UniformListScrollHandle::new(),
            _load: None,
            _subs: subs,
        };
        this.on_state(cx);
        this.show(tab, cx);
        this
    }

    pub fn show(&mut self, tab: ContainerTab, cx: &mut Context<Self>) {
        self.tab = tab;
        let key = self.key.clone();
        self.state.update(cx, |s, _| s.watch_usage(&key, tab == ContainerTab::Details));
        cx.notify();
    }

    /// Puts the cursor in the log's find box.
    pub fn focus_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab != ContainerTab::Logs {
            self.show(ContainerTab::Logs, cx);
        }
        let logs = self.logs_view(window, cx);
        logs.update(cx, |l, cx| l.focus_find(window, cx));
    }

    fn logs_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<LogsView> {
        let (state, key) = (self.state.clone(), self.key.clone());
        self.logs.get_or_insert_with(|| cx.new(|cx| LogsView::new(state, key, window, cx))).clone()
    }

    fn on_state(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let Some(c) = self.state.read(cx).container(&self.key) else {
            // Deleted, or its engine stopped; either way what comes back is read again.
            self.seen = None;
            return;
        };
        self.name = c.name.clone();
        let now = c.state;
        if self.seen == Some(now) {
            return;
        }
        let came_up = self.seen != Some(ContainerState::Running) && now == ContainerState::Running;
        let first = self.seen.is_none() && self.details.is_none();
        self.seen = Some(now);
        self.load(cx);
        // A log ends with the container, so a restart needs it read again.
        if came_up
            && !first
            && let Some(l) = &self.logs
        {
            l.update(cx, |l, cx| l.start(cx));
        }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(docker) = self.state.read(cx).hub.docker(&self.key.engine) else { return };
        let id = self.key.id.clone();
        self._load = Some(cx.spawn(async move |this, cx| {
            let r = containerui_core::run(async move { api::inspect_container(&docker, &id).await }).await;
            let _ = this.update(cx, |this, cx| {
                match r {
                    Ok(d) => {
                        this.json = d.raw_json.lines().map(|l| SharedString::from(l.to_string())).collect();
                        this.details = Some(d);
                        this.error = None;
                    }
                    Err(e) => this.error = Some(e.to_string()),
                }
                cx.notify();
            });
        }));
    }

    fn navigator(&self, cx: &mut Context<Self>) -> Navigate {
        let view = cx.entity().downgrade();
        Rc::new(move |nav, _, cx| {
            let _ = view.update(cx, |_, cx| cx.emit(nav));
        })
    }

    /// "Running on Docker Desktop, at localhost:5432".
    fn render_status(&self, c: &Container, cx: &App) -> Div {
        let engine = self.state.read(cx).engine_name(&c.engine);
        let how = match c.state {
            _ if c.failed() => match c.exit_code() {
                Some(code) => format!("Stopped with error {code}, on {engine}"),
                None => format!("Stopped with an error, on {engine}"),
            },
            ContainerState::Exited => format!("Stopped, on {engine}"),
            ContainerState::Created => format!("Not started yet, on {engine}"),
            ContainerState::Running if c.status.contains("(unhealthy)") => format!("Running but unhealthy, on {engine}"),
            state => format!("{} on {engine}", state.label()),
        };
        let mut ports: Vec<u16> = c.ports.iter().filter(|p| p.protocol == "tcp").filter_map(|p| p.public).collect();
        ports.dedup();
        if !c.is_running() {
            ports.clear();
        }
        h_flex()
            .gap(px(8.))
            .text_color(Palette::muted())
            .child(ui::container_dot(c))
            .child(if ports.is_empty() { how } else { format!("{how}, at") })
            .children(ports.into_iter().take(4).map(|p| ui::link(("port", p as usize), format!("localhost:{p}")).on_click(move |_, _, cx| cx.open_url(&format!("http://localhost:{p}")))))
    }

    fn render_header(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (key, nav) = (self.key.clone(), self.navigator(cx));
        let tools = (self.tab == ContainerTab::Logs).then(|| self.logs_view(window, cx).update(cx, |l, cx| l.tools(cx)));
        let s = self.state.read(cx);
        let c = s.container(&key).cloned();
        let busy = s.is_busy(&key);
        let (s1, s2, s3) = (self.state.clone(), self.state.clone(), self.state.clone());
        let (k1, k2) = (key.clone(), key);
        v_flex()
            .flex_none()
            .px(px(32.))
            .pt(px(20.))
            .child(ui::back_link(Section::Containers.label()).on_click(cx.listener(|_, _, _, cx| cx.emit(Nav::List(Section::Containers)))))
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(ui::title(self.name.clone()))
                            .children(c.as_ref().map(|c| self.render_status(c, cx))),
                    )
                    .when_some(c, |d, c| {
                        let running = c.is_running();
                        d.child(Button::new("toggle").outline().loading(busy).disabled(busy).label(if running { "Stop" } else { "Start" }).on_click(move |_, _, cx| {
                            s1.update(cx, |s, cx| if running { s.stop_container(&k1, cx) } else { s.start_container(&k1, cx) })
                        }))
                        .child(Button::new("terminal").outline().label("Terminal").disabled(!running).on_click(move |_, _, cx| s2.update(cx, |s, cx| s.open_terminal(&k2, cx))))
                        .child(
                            Button::new("more")
                                .outline()
                                .icon(ui::icon(IconName::Ellipsis))
                                .tooltip("More")
                                .accessibility_label("More")
                                .dropdown_menu(move |m, _, _| container_menu(s3.clone(), nav.clone(), &c, true, m)),
                        )
                    }),
            )
            .child(
                h_flex()
                    .pt(px(14.))
                    .items_end()
                    .child(
                        div().flex_1().min_w_0().child(
                            TabBar::new("container-tabs")
                                .underline()
                                .selected_index(TABS.iter().position(|t| t.0 == self.tab).unwrap_or(0))
                                .children(TABS.iter().map(|(_, label)| Tab::new().label(*label)))
                                .on_click(cx.listener(|this, ix: &usize, _, cx| this.show(TABS[*ix].0, cx))),
                        ),
                    )
                    // The tabs draw the line under themselves. This carries it on to the edge.
                    .children(tools.map(|t| div().pb(px(6.)).border_b_1().border_color(Palette::border()).child(t))),
            )
    }

    fn render_details(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(d) = &self.details else {
            return match &self.error {
                Some(e) => ui::empty("Couldn't read this container", Some(e.clone().into())).into_any_element(),
                None => ui::empty("Loading…", None).into_any_element(),
            };
        };
        let s = self.state.read(cx);
        let running = d.state == ContainerState::Running;
        let image = s.images.iter().find(|i| i.engine == self.key.engine && (i.reference() == d.image || i.id == d.image)).map(|i| i.key());
        let image_name = short_image(&d.image).to_string();
        let time = |t: chrono::DateTime<chrono::Utc>| ui::text_value(format!("{} ({})", full_time(t), relative_time(t)));
        let mut rows: Vec<(&'static str, AnyElement)> = vec![];
        if let Some(u) = s.usage.as_ref().filter(|_| running) {
            let memory = if u.memory_limit > 0 { format!("{} of {}", format_size(u.memory as i64), format_size(u.memory_limit as i64)) } else { format_size(u.memory as i64) };
            rows.push(("Using", ui::text_value(format!("{:.1}% CPU, {memory} memory", u.cpu_percent))));
        }
        rows.push((
            "Image",
            match image {
                Some(key) => ui::link("image-link", image_name).on_click(cx.listener(move |_, _, _, cx| cx.emit(Nav::ShowImage(key.clone())))).into_any_element(),
                None => ui::text_value(image_name),
            },
        ));
        rows.push(("ID", ui::mono_value(d.short_id().to_string(), cx)));
        rows.extend(d.created.map(|t| ("Made", time(t))));
        if running {
            rows.extend(d.started_at.map(|t| ("Started", time(t))));
        } else {
            rows.extend(d.finished_at.map(|t| ("Stopped", time(t))));
            rows.extend(d.exit_code.map(|c| ("Exit code", ui::text_value(c.to_string()))));
        }
        if let Some(e) = d.error.clone().filter(|e| !e.is_empty()) {
            rows.push(("Error", div().text_color(Palette::red_text()).child(e).into_any_element()));
        }
        rows.extend(d.health.clone().map(|h| ("Health", ui::text_value(h))));
        rows.extend(d.command.clone().map(|c| ("Command", ui::mono_value(c, cx))));
        rows.extend(d.entrypoint.clone().map(|e| ("Entrypoint", ui::mono_value(e, cx))));
        rows.extend(d.working_dir.clone().filter(|w| !w.is_empty()).map(|w| ("Folder", ui::mono_value(w, cx))));
        rows.push(("Restarts", ui::text_value(d.restart_policy.clone().unwrap_or_else(|| "no".into()))));
        rows.extend(d.platform.clone().map(|p| ("Platform", ui::text_value(p))));

        let line = || h_flex().flex_none().gap(px(12.)).py(px(4.));
        let mut labels: Vec<(String, String)> = d.labels.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        labels.sort();

        v_flex()
            .id("details")
            .size_full()
            .overflow_y_scroll()
            .px(px(32.))
            .pt(px(20.))
            .pb(px(32.))
            .child(ui::details(rows, 110.))
            .child(ui::section("Ports"))
            .when(d.ports.is_empty(), |el| el.child(ui::muted("None.")))
            .children(d.ports.iter().map(|p| {
                line().child(match p.public {
                    Some(port) => format!("{port} on this PC goes to {} in the container{}", p.private, if p.protocol == "tcp" { "" } else { " (UDP)" }),
                    None => format!("{}/{} isn't open on this PC", p.private, p.protocol),
                })
            }))
            .child(ui::section("Storage"))
            .when(d.mounts.is_empty(), |el| el.child(ui::muted("None. Its files go when it's deleted.")))
            .children(d.mounts.iter().enumerate().map(|(i, m)| {
                let source = m.name.clone().unwrap_or_else(|| m.source.clone());
                let volume = (m.kind == "volume").then(|| m.name.clone()).flatten().map(|v| Key::new(&self.key.engine, v));
                line()
                    .child(match volume {
                        Some(key) => ui::link(("mount", i), source).max_w(px(360.)).truncate().on_click(cx.listener(move |_, _, _, cx| cx.emit(Nav::ShowVolume(key.clone())))).into_any_element(),
                        None => ui::mono(source, cx).max_w(px(360.)).truncate().into_any_element(),
                    })
                    .child(ui::muted("at"))
                    .child(ui::mono(m.destination.clone(), cx))
                    .when(!m.read_write, |el| el.child(ui::muted("read-only")))
            }))
            .child(ui::section("Networks"))
            .when(d.networks.is_empty(), |el| el.child(ui::muted("None.")))
            .children(d.networks.iter().enumerate().map(|(i, n)| {
                let key = self.state.read(cx).networks.iter().find(|x| x.engine == self.key.engine && x.name == n.network).map(|x| x.key());
                line()
                    .child(match key {
                        Some(key) => ui::link(("net", i), n.network.clone()).on_click(cx.listener(move |_, _, _, cx| cx.emit(Nav::ShowNetwork(key.clone())))).into_any_element(),
                        None => div().child(n.network.clone()).into_any_element(),
                    })
                    .child(ui::mono(n.ip.clone().unwrap_or_default(), cx).text_color(Palette::muted()))
            }))
            .when(!d.env.is_empty(), |el| el.child(self.render_env(d, cx)))
            .when(!labels.is_empty(), |el| el.child(ui::section("Labels")).children(labels.into_iter().map(|(k, v)| ui::pair(k, v, cx))))
            .child(self.render_json(d, cx))
            .into_any_element()
    }

    fn render_env(&self, d: &ContainerDetails, cx: &mut Context<Self>) -> Div {
        let show = self.show_secrets;
        let has_secrets = d.env.iter().any(|(k, _)| is_secret_name(k));
        let dotenv: String = d.env.iter().map(|(k, v)| format!("{k}={}\n", if v.contains(char::is_whitespace) { quote(v) } else { v.clone() })).collect();
        v_flex()
            .flex_none()
            .child(
                h_flex()
                    .items_end()
                    .child(ui::section("Variables").flex_1())
                    .when(has_secrets, |el| {
                        el.child(Button::new("secrets").ghost().small().label(if show { "Hide passwords" } else { "Show passwords" }).on_click(cx.listener(|this, _, _, cx| {
                            this.show_secrets = !this.show_secrets;
                            cx.notify();
                        })))
                    })
                    .child(Button::new("copy-env").ghost().small().label("Copy as .env").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(dotenv.clone())))),
            )
            .children(d.env.iter().map(|(k, v)| ui::pair(k.clone(), if is_secret_name(k) && !show { MASK.to_string() } else { v.clone() }, cx)))
    }

    /// Everything the engine says about the container, folded away until asked for.
    fn render_json(&self, d: &ContainerDetails, cx: &mut Context<Self>) -> Div {
        let mono = cx.theme().mono_font_family.clone();
        let json = d.raw_json.clone();
        let open = self.show_json;
        v_flex()
            .flex_none()
            .pt(px(22.))
            .gap(px(10.))
            .child(
                h_flex()
                    .child(
                        ui::disclosure("json-toggle", "Everything the engine says about it", open)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_json = !this.show_json;
                                cx.notify();
                            })),
                    )
                    .when(open, |el| {
                        el.child(Button::new("copy-json").ghost().small().label("Copy").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(json.clone()))))
                    }),
            )
            .when(open, |el| {
                el.child(
                    div().h(px(420.)).rounded(px(5.)).border_1().border_color(Palette::divider()).bg(Palette::code()).child(
                        uniform_list(
                            "json",
                            self.json.len(),
                            cx.processor(move |this, range: std::ops::Range<usize>, _, _| {
                                range
                                    .map(|ix| {
                                        div()
                                            .px(px(12.))
                                            .h(px(20.))
                                            .font_family(mono.clone())
                                            .text_size(px(13.))
                                            .text_color(Palette::text2())
                                            .whitespace_nowrap()
                                            .child(this.json[ix].clone())
                                    })
                                    .collect()
                            }),
                        )
                        .track_scroll(&self.json_scroll)
                        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                        .size_full(),
                    ),
                )
            })
    }

    /// In place of a container that isn't there: deleted, or its engine isn't running.
    fn render_gone(&self, cx: &mut Context<Self>) -> Div {
        let s = self.state.read(cx);
        let gone = ui::gone(s, &self.key.engine, &self.name);
        let Some(image) = self.details.as_ref().map(|d| d.image.clone()).filter(|_| s.is_running(&self.key.engine)) else { return gone };
        let again = RunPrefill { image: Some(image), name: Some(self.name.clone()), engine: Some(self.key.engine.clone()) };
        gone.child(Button::new("run-again").outline().mt(px(8.)).label("Run it again").on_click(cx.listener(move |_, _, _, cx| cx.emit(Nav::Run(again.clone())))))
    }
}

impl Render for ContainerPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header = self.render_header(window, cx);
        let here = self.state.read(cx).container(&self.key).is_some();
        let body = match self.tab {
            _ if !here => self.render_gone(cx).into_any_element(),
            ContainerTab::Logs => self.logs_view(window, cx).into_any_element(),
            ContainerTab::Files => {
                let (state, key) = (self.state.clone(), self.key.clone());
                self.files.get_or_insert_with(|| cx.new(|cx| FilesView::new(state, key, window, cx))).clone().into_any_element()
            }
            ContainerTab::Details => self.render_details(cx),
        };
        v_flex().size_full().bg(Palette::editor()).child(header).child(div().flex_1().min_h_0().child(body))
    }
}
