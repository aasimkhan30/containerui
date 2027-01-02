//! Browsing a running container's files: a folder tree, the folder's contents and a preview.

use std::collections::{BTreeMap, HashSet};

use containerui_core::api;
use containerui_core::model::{FileEntry, Key};
use containerui_core::util::{format_size, from_unix, join_path, parent_path, short_time};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::component::Disableable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::state::{AppState, Tone};
use crate::theme::Palette;
use crate::ui;

const PREVIEW_LINES: usize = 40;

pub struct FilesView {
    state: Entity<AppState>,
    key: Key,
    path: String,
    entries: Vec<FileEntry>,
    loading: bool,
    error: Option<String>,
    selected: Option<String>,
    preview: Option<Result<String, String>>,
    /// Sub-folders seen in each folder, for the tree.
    folders: BTreeMap<String, Vec<String>>,
    expanded: HashSet<String>,
    uploading: bool,
    load: Option<Task<()>>,
    preview_task: Option<Task<()>>,
}

impl FilesView {
    pub fn new(state: Entity<AppState>, key: Key, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            state,
            key,
            path: "/".into(),
            entries: vec![],
            loading: false,
            error: None,
            selected: None,
            preview: None,
            folders: BTreeMap::new(),
            expanded: HashSet::from(["/".to_string()]),
            uploading: false,
            load: None,
            preview_task: None,
        };
        this.open("/".into(), cx);
        this
    }

    fn running(&self, cx: &App) -> bool {
        self.state.read(cx).container(&self.key).map(|c| c.is_running()).unwrap_or(false)
    }

    pub fn open(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(docker) = self.state.read(cx).hub.docker(&self.key.engine) else { return };
        if !self.running(cx) {
            return;
        }
        self.path = path.clone();
        self.selected = None;
        self.preview = None;
        self.loading = true;
        self.error = None;
        // Expand every folder down to this one.
        let mut p = path.clone();
        loop {
            self.expanded.insert(p.clone());
            if p == "/" {
                break;
            }
            p = parent_path(&p);
        }
        let id = self.key.id.clone();
        self.load = Some(cx.spawn(async move |this, cx| {
            let p = path.clone();
            let r = containerui_core::run(async move { api::list_files(&docker, &id, &p).await }).await;
            let _ = this.update(cx, |this, cx| {
                if this.path != path {
                    return;
                }
                this.loading = false;
                match r {
                    Ok(entries) => {
                        this.folders.insert(path.clone(), entries.iter().filter(|e| e.is_dir).map(|e| e.name.clone()).collect());
                        this.entries = entries;
                    }
                    Err(e) => {
                        this.entries.clear();
                        this.error = Some(e.to_string());
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn select(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(e) = self.entries.iter().find(|e| e.name == name).cloned() else { return };
        self.selected = Some(name);
        self.preview = None;
        self.preview_task = None;
        if !e.is_dir {
            let Some(docker) = self.state.read(cx).hub.docker(&self.key.engine) else { return };
            let id = self.key.id.clone();
            let path = join_path(&self.path, &e.name);
            self.preview_task = Some(cx.spawn(async move |this, cx| {
                let r = containerui_core::run(async move { api::tail_file(&docker, &id, &path, PREVIEW_LINES).await }).await;
                let _ = this.update(cx, |this, cx| {
                    this.preview = Some(r.map_err(|e| e.to_string()));
                    cx.notify();
                });
            }));
        }
        cx.notify();
    }

    fn activate(&mut self, name: String, cx: &mut Context<Self>) {
        if let Some(e) = self.entries.iter().find(|e| e.name == name) {
            if e.is_dir {
                let p = join_path(&self.path, &e.name);
                self.open(p, cx);
            } else {
                self.select(name, cx);
            }
        }
    }

    fn upload(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Upload".into()) });
        let (state, Key { engine, id }, folder) = (self.state.clone(), self.key.clone(), self.path.clone());
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(docker) = state.update(cx, |s, _| s.hub.docker(&engine)) else { return };
            let _ = this.update(cx, |this, cx| {
                this.uploading = true;
                cx.notify();
            });
            let n = paths.len();
            let f = folder.clone();
            let r = containerui_core::run(async move { api::upload(&docker, &id, &f, paths).await }).await;
            let _ = this.update(cx, |this, cx| {
                this.uploading = false;
                let msg = match &r {
                    Ok(()) => (Tone::Success, format!("Uploaded {n} file{} to {folder}.", if n == 1 { "" } else { "s" })),
                    Err(e) => (Tone::Error, format!("Couldn't upload: {e}")),
                };
                this.state.update(cx, |s, cx| s.notify(msg.0, msg.1, cx));
                let p = this.path.clone();
                this.open(p, cx);
            });
        })
        .detach();
    }

    /// Copies the selected file or folder to a folder on this computer.
    fn download(&mut self, open_after: bool, cx: &mut Context<Self>) {
        let Some(name) = self.selected.clone() else { return };
        let source = join_path(&self.path, &name);
        let (state, Key { engine, id }) = (self.state.clone(), self.key.clone());
        let dest = if open_after {
            let dir = std::env::temp_dir().join("ContainerUI").join(&id[..12.min(id.len())]);
            Some(dir)
        } else {
            None
        };
        let rx = if dest.is_none() {
            Some(cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Download here".into()) }))
        } else {
            None
        };
        cx.spawn(async move |_, cx| {
            let folder = match (dest, rx) {
                (Some(d), _) => d,
                (None, Some(rx)) => match rx.await {
                    Ok(Ok(Some(mut p))) if !p.is_empty() => p.remove(0),
                    _ => return,
                },
                _ => return,
            };
            let Some(docker) = state.update(cx, |s, _| s.hub.docker(&engine)) else { return };
            let (f, s) = (folder.clone(), source.clone());
            let r = containerui_core::run(async move { api::download(&docker, &id, &s, &f).await }).await;
            state.update(cx, |st, cx| match r {
                Ok(()) => {
                    let local = folder.join(&name);
                    if open_after {
                        cx.open_with_system(&local);
                    } else {
                        st.notify(Tone::Success, format!("Downloaded {name} to {}.", folder.display()), cx);
                        cx.reveal_path(&local);
                    }
                }
                Err(e) => st.notify(Tone::Error, format!("Couldn't download {name}: {e}"), cx),
            });
        })
        .detach();
    }

    fn render_path_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut crumbs: Vec<(String, String)> = vec![("/".into(), "/".into())];
        let mut acc = String::new();
        for part in self.path.split('/').filter(|p| !p.is_empty()) {
            acc.push('/');
            acc.push_str(part);
            crumbs.push((part.to_string(), acc.clone()));
        }
        let mono = cx.theme().mono_font_family.clone();
        let at_root = self.path == "/";
        h_flex()
            .px(px(32.))
            .py(px(12.))
            .gap(px(6.))
            .child(ui::icon_button("up", IconName::ArrowUp, "Up one folder").disabled(at_root).on_click(cx.listener(|this, _, _, cx| {
                let p = parent_path(&this.path);
                this.open(p, cx);
            })))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(Palette::divider())
                    .font_family(mono)
                    .text_size(px(12.))
                    .children(crumbs.into_iter().enumerate().map(|(i, (label, path))| {
                        h_flex()
                            .when(i > 1, |d| d.child(div().px(px(2.)).text_color(Palette::faint()).child("/")))
                            .child(
                                div()
                                    .id(("crumb", i))
                                    .px(px(3.))
                                    .rounded(px(3.))
                                    .cursor_pointer()
                                    .text_color(Palette::text2())
                                    .hover(|s| s.bg(Palette::hover()).text_color(Palette::text()))
                                    .child(label)
                                    .on_click(cx.listener(move |this, _, _, cx| this.open(path.clone(), cx))),
                            )
                    })),
            )
            .child(ui::icon_button("refresh-files", IconName::RefreshCw, "Refresh").on_click(cx.listener(|this, _, _, cx| {
                let p = this.path.clone();
                this.open(p, cx);
            })))
            .child(
                Button::new("upload")
                    .outline()
                    .small()
                    .icon(ui::icon(IconName::Upload))
                    .label("Upload")
                    .loading(self.uploading)
                    .on_click(cx.listener(|this, _, _, cx| this.upload(cx))),
            )
    }

    fn render_tree(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut rows = vec![];
        self.tree_rows("/", 0, &mut rows);
        v_flex()
            .id("file-tree")
            .w(px(180.))
            .flex_none()
            .h_full()
            .py(px(4.))
            .overflow_y_scroll()
            .border_r_1()
            .border_color(Palette::divider())
            .children(rows.into_iter().enumerate().map(|(i, (path, name, depth, open))| {
                let on = path == self.path;
                let p = path.clone();
                let known = self.folders.contains_key(&path);
                h_flex()
                    .id(("tree", i))
                    .h(px(22.))
                    .pl(px(6. + depth as f32 * 12.))
                    .pr(px(6.))
                    .gap(px(4.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(Palette::selected()))
                    .when(!on, |d| d.hover(|s| s.bg(Palette::hover())))
                    .child(
                        ui::icon(if open && known { IconName::ChevronDown } else { IconName::ChevronRight })
                            .xsmall()
                            .text_color(Palette::faint()),
                    )
                    .child(ui::icon(if open { IconName::FolderOpen } else { IconName::Folder }).xsmall().text_color(Palette::folder()))
                    .child(div().truncate().child(name))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.path == p && this.expanded.contains(&p) && p != "/" {
                            this.expanded.remove(&p);
                            cx.notify();
                        } else {
                            this.open(p.clone(), cx);
                        }
                    }))
            }))
    }

    fn tree_rows(&self, path: &str, depth: usize, out: &mut Vec<(String, String, usize, bool)>) {
        let open = self.expanded.contains(path);
        let name = if path == "/" { "/".to_string() } else { path.rsplit('/').next().unwrap_or(path).to_string() };
        out.push((path.to_string(), name, depth, open));
        if !open {
            return;
        }
        if let Some(children) = self.folders.get(path) {
            for c in children {
                self.tree_rows(&join_path(path, c), depth + 1, out);
            }
        }
    }

    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let header = h_flex()
            .h(px(28.))
            .px(px(12.))
            .gap(px(8.))
            .border_b_1()
            .border_color(Palette::divider())
            .text_size(px(12.))
            .text_color(Palette::muted())
            .child(div().flex_1().child("Name"))
            .child(div().w(px(80.)).text_right().child("Size"))
            .child(div().w(px(130.)).child("Modified"));
        let row = |id: ElementId, icon: IconName, color: Hsla, name: String, size: String, modified: String, on: bool| {
            h_flex()
                .id(id)
                .h(px(26.))
                .px(px(12.))
                .gap(px(8.))
                .cursor_pointer()
                .when(on, |d| d.bg(Palette::selected()))
                .when(!on, |d| d.hover(|s| s.bg(Palette::hover())))
                .child(h_flex().flex_1().min_w_0().gap(px(8.)).child(ui::icon(icon).small().text_color(color)).child(div().truncate().child(name)))
                .child(div().w(px(80.)).text_right().text_color(Palette::muted()).child(size))
                .child(div().w(px(130.)).text_color(Palette::muted()).child(modified))
        };
        let mut body = v_flex().id("file-list").flex_1().min_h_0().overflow_y_scroll();
        if self.path != "/" {
            body = body.child(row("up-row".into(), IconName::CornerLeftUp, Palette::faint(), "..".into(), String::new(), String::new(), false).on_click(
                cx.listener(|this, _, _, cx| {
                    let p = parent_path(&this.path);
                    this.open(p, cx);
                }),
            ));
        }
        for (i, e) in self.entries.iter().enumerate() {
            let on = self.selected.as_deref() == Some(e.name.as_str());
            let (icon, color) = if e.is_dir { (IconName::Folder, Palette::folder()) } else { (IconName::File, Palette::muted()) };
            let name = e.name.clone();
            body = body.child(
                row(
                    ("file", i).into(),
                    icon,
                    color,
                    e.name.clone(),
                    if e.is_dir { String::new() } else { format_size(e.size) },
                    e.modified.and_then(from_unix).map(short_time).unwrap_or_default(),
                    on,
                )
                .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                    if ev.click_count() >= 2 {
                        this.activate(name.clone(), cx);
                    } else {
                        this.select(name.clone(), cx);
                    }
                })),
            );
        }
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(header)
            .when(self.loading && self.entries.is_empty(), |d| d.child(ui::empty("Loading…", None)))
            .when_some(self.error.clone(), |d, e| d.child(ui::empty("Couldn't open this folder", Some(e.into()))))
            .when(!self.loading && self.error.is_none() && self.entries.is_empty(), |d| d.child(ui::empty("This folder is empty", None)))
            .when(!self.entries.is_empty(), |d| d.child(body))
    }

    fn render_preview(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mono = cx.theme().mono_font_family.clone();
        let entry = self.selected.as_ref().and_then(|n| self.entries.iter().find(|e| &e.name == n)).cloned();
        let body = match entry {
            None => ui::empty("Nothing selected", Some("Pick a file to see its details.".into())).into_any_element(),
            Some(e) => {
                let full = join_path(&self.path, &e.name);
                let copy = full.clone();
                v_flex()
                    .size_full()
                    .gap(px(12.))
                    .p(px(14.))
                    .child(
                        v_flex()
                            .gap(px(2.))
                            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).truncate().child(e.name.clone()))
                            .child(div().font_family(mono.clone()).text_size(px(11.)).text_color(Palette::faint()).truncate().child(full.clone())),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .child(Button::new("download").primary().small().icon(ui::icon(IconName::Download)).label("Download").on_click(cx.listener(
                                |this, _, _, cx| this.download(false, cx),
                            )))
                            .child(Button::new("copy-path").outline().small().icon(ui::icon(IconName::Copy)).label("Copy path").on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                            })),
                    )
                    .child(ui::details(
                        vec![
                            ("Size", ui::text_value(if e.is_dir { "Folder".to_string() } else { format_size(e.size) })),
                            ("Modified", ui::text_value(e.modified.and_then(from_unix).map(short_time).unwrap_or_else(|| "—".into()))),
                            ("Owner · mode", ui::mono_value(format!("{} · {}", e.owner, e.mode), cx)),
                        ],
                        90.,
                    ))
                    .when(!e.is_dir, |d| {
                        d.child(
                            h_flex()
                                .pt(px(4.))
                                .child(ui::hint(format!("Last {PREVIEW_LINES} lines")).flex_1())
                                .child(
                                    div()
                                        .id("open-editor")
                                        .text_size(px(12.))
                                        .text_color(Palette::accent())
                                        .cursor_pointer()
                                        .hover(|s| s.underline())
                                        .child("Open in editor")
                                        .on_click(cx.listener(|this, _, _, cx| this.download(true, cx))),
                                ),
                        )
                        .child(
                            div()
                                .id("preview")
                                .flex_1()
                                .min_h_0()
                                .overflow_scroll()
                                .p(px(8.))
                                .rounded(px(4.))
                                .bg(Palette::code())
                                .font_family(mono.clone())
                                .text_size(px(11.))
                                .text_color(Palette::text2())
                                .child(match &self.preview {
                                    None => "Loading…".to_string(),
                                    Some(Ok(t)) if t.is_empty() => "(empty)".to_string(),
                                    Some(Ok(t)) => t.clone(),
                                    Some(Err(e)) => e.clone(),
                                }),
                        )
                    })
                    .into_any_element()
            }
        };
        div().w(px(300.)).flex_none().h_full().border_l_1().border_color(Palette::divider()).bg(Palette::panel()).child(body)
    }
}

impl Render for FilesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.running(cx) {
            return ui::empty("The container isn't running", Some("Start it to browse its files.".into())).into_any_element();
        }
        if self.entries.is_empty() && !self.loading && self.error.is_none() && self.load.is_none() {
            self.open("/".into(), cx);
        }
        v_flex()
            .size_full()
            .child(self.render_path_bar(cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .mx(px(32.))
                    .mb(px(24.))
                    .border_1()
                    .border_color(Palette::divider())
                    .rounded(px(4.))
                    .overflow_hidden()
                    .items_stretch()
                    .child(self.render_tree(cx))
                    .child(self.render_list(cx))
                    .child(self.render_preview(cx)),
            )
            .into_any_element()
    }
}
