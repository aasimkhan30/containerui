//! Images: the list, and details for the selected one.

use containerui_core::api;
use containerui_core::model::{Image, ImageDetails};
use containerui_core::util::{format_size, is_secret_name, mask_value, relative_time, short_time};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableEvent, TableState};
use gpui_kit::component::{Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::component::Disableable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::confirm::confirm;
use crate::nav::{Nav, Navigate, RunPrefill, emitter};
use crate::state::AppState;
use crate::theme::Palette;
use crate::ui;

pub struct Rows {
    rows: Vec<(Image, usize)>,
    state: Entity<AppState>,
    nav: Navigate,
}

impl Rows {
    fn rebuild(&mut self, cx: &App) {
        let s = self.state.read(cx);
        let mut rows: Vec<(Image, usize)> = s.images.iter().map(|i| (i.clone(), s.containers_using_image(&i.id).len())).collect();
        rows.sort_by(|a, b| a.0.is_dangling().cmp(&b.0.is_dangling()).then(a.0.repository.cmp(&b.0.repository)).then(a.0.tag.cmp(&b.0.tag)));
        self.rows = rows;
    }

    fn menu(state: Entity<AppState>, nav: Navigate, image: Image, menu: PopupMenu) -> PopupMenu {
        let reference = if image.is_dangling() { image.id.clone() } else { image.reference() };
        let (r1, r2, r3) = (reference.clone(), reference.clone(), reference.clone());
        let (s1, s2) = (state.clone(), state.clone());
        let id = image.id.clone();
        let dangling = image.is_dangling();
        menu.item(PopupMenuItem::new("Run container").icon(ui::icon(IconName::Play)).disabled(dangling).on_click(move |_, w, cx| {
            nav(Nav::Run(RunPrefill { image: Some(r1.clone()), name: None }), w, cx)
        }))
        .item(PopupMenuItem::new("Pull latest").icon(ui::icon(IconName::Download)).disabled(dangling).on_click(move |_, _, cx| {
            s1.update(cx, |s, cx| pull(s, r2.clone(), cx))
        }))
        .item(PopupMenuItem::new("Copy image ID").icon(ui::icon(IconName::Copy)).on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(id.clone()))
        }))
        .separator()
        .item(PopupMenuItem::new("Delete").icon(ui::icon(IconName::Trash)).danger().on_click(move |_, w, cx| delete(&s2, r3.clone(), w, cx)))
    }
}

pub fn pull(s: &mut AppState, reference: String, cx: &mut Context<AppState>) {
    let key = format!("pull:{reference}");
    s.perform(key, format!("Couldn't pull {reference}"), move |d| async move {
        api::pull_image(&d, &reference, |_| {}).await?;
        Ok(Some(format!("Pulled {reference}.")))
    }, cx);
}

fn delete(state: &Entity<AppState>, reference: String, window: &mut Window, cx: &mut App) {
    let s = state.clone();
    confirm(state, format!("Delete {reference}?"), "Containers made from it must be deleted first.", "Delete", window, cx, move |_, cx| {
        let r = reference.clone();
        s.update(cx, |s, cx| {
            s.perform(format!("image:{r}"), format!("Couldn't delete {r}"), move |d| async move {
                api::remove_image(&d, &r, false).await?;
                Ok(Some(format!("Deleted {r}.")))
            }, cx)
        });
    });
}

impl TableDelegate for Rows {
    fn columns_count(&self, _: &App) -> usize {
        4
    }
    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }
    fn column(&self, col: usize, _: &App) -> Column {
        match col {
            0 => Column::new("repo", "Repository").width(px(360.)).min_width(px(180.)),
            1 => Column::new("tag", "Tag").width(px(120.)),
            2 => Column::new("size", "Size").width(px(90.)).text_right(),
            _ => Column::new("created", "Created").width(px(130.)),
        }
    }
    fn cell_label(&self, row: usize, col: usize, _: &App) -> Option<SharedString> {
        let (i, used) = self.rows.get(row)?;
        Some(match col {
            0 => format!("{}, {}", if i.is_dangling() { "untagged".into() } else { i.repository.clone() }, used_label(*used)).into(),
            1 => i.tag.clone().into(),
            2 => format_size(i.size).into(),
            _ => i.created.map(relative_time).unwrap_or_default().into(),
        })
    }
    fn context_menu(&mut self, row: usize, menu: PopupMenu, _: &mut Window, _: &mut Context<TableState<Self>>) -> PopupMenu {
        match self.rows.get(row) {
            Some((i, _)) => Self::menu(self.state.clone(), self.nav.clone(), i.clone(), menu),
            None => menu,
        }
    }
    fn render_td(&mut self, row: usize, col: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let el: AnyElement = (|| -> AnyElement {
        let Some((i, used)) = self.rows.get(row).cloned() else { return div().into_any_element() };
        match col {
            0 => h_flex()
                .gap(px(10.))
                .min_w_0()
                .child(ui::icon(IconName::Layers).small().text_color(Palette::muted()))
                .child(
                    v_flex()
                        .min_w_0()
                        .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(if i.is_dangling() { format!("<untagged> {}", i.short_id()) } else { i.repository.clone() }))
                        .child(div().text_size(px(12.)).text_color(if used == 0 { Palette::yellow() } else { Palette::muted() }).child(used_label(used))),
                )
                .into_any_element(),
            1 => ui::mono(i.tag.clone(), cx).text_color(Palette::text2()).truncate().into_any_element(),
            2 => div().w_full().text_right().text_color(Palette::text2()).child(format_size(i.size)).into_any_element(),
            _ => div().text_color(Palette::muted()).child(i.created.map(relative_time).unwrap_or_default()).into_any_element(),
        }
    })();
        ui::cell(el)
    }
    fn render_empty(&mut self, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        if self.state.read(cx).loaded { ui::empty("No images", Some("Pull one, or run a container to pull its image.".into())) } else { ui::empty("Loading images…", None) }
    }
}

fn used_label(n: usize) -> String {
    match n {
        0 => "Not used".into(),
        1 => "Used by 1 container".into(),
        n => format!("Used by {n} containers"),
    }
}

pub struct ImagesView {
    state: Entity<AppState>,
    table: Entity<TableState<Rows>>,
    selected: Option<String>,
    details: Option<Result<ImageDetails, String>>,
    pull: Entity<InputState>,
    _load: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Nav> for ImagesView {}

impl ImagesView {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let nav = emitter(cx);
        let table = cx.new(|cx| TableState::new(Rows { rows: vec![], state: state.clone(), nav }, window, cx).col_movable(false).sortable(false));
        let pull = cx.new(|cx| InputState::new(window, cx).placeholder("Image, such as nginx:latest"));
        let subs = vec![
            cx.observe(&state, |this, _, cx| this.rebuild(cx)),
            cx.subscribe(&table, |this, table, ev: &TableEvent, cx| match ev {
                TableEvent::SelectRow(row) => {
                    if let Some((i, _)) = table.read(cx).delegate().rows.get(*row) {
                        let id = i.id.clone();
                        this.show(id, cx);
                    }
                }
                TableEvent::DoubleClickedRow(row) => {
                    if let Some((i, _)) = table.read(cx).delegate().rows.get(*row)
                        && !i.is_dangling() {
                            cx.emit(Nav::Run(RunPrefill { image: Some(i.reference()), name: None }));
                        }
                }
                _ => {}
            }),
        ];
        let mut this = Self { state, table, selected: None, details: None, pull, _load: None, _subs: subs };
        this.rebuild(cx);
        this
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected.clone();
        self.table.update(cx, |t, cx| {
            t.delegate_mut().rebuild(cx);
            match selected.as_ref().and_then(|id| t.delegate().rows.iter().position(|(i, _)| &i.id == id)) {
                Some(ix) => {
                    if t.selected_row() != Some(ix) {
                        t.set_selected_row(ix, cx)
                    }
                }
                None => t.clear_selection(cx),
            }
            t.refresh(cx);
        });
        if let Some(id) = &selected
            && !self.state.read(cx).images.iter().any(|i| &i.id == id) {
                self.selected = None;
                self.details = None;
            }
        cx.notify();
    }

    pub fn select(&mut self, id: &str, cx: &mut Context<Self>) {
        self.table.update(cx, |t, cx| {
            if let Some(ix) = t.delegate().rows.iter().position(|(i, _)| i.id == id) {
                t.set_selected_row(ix, cx);
                t.scroll_to_row(ix, cx);
            }
        });
        self.show(id.to_string(), cx);
    }

    fn show(&mut self, id: String, cx: &mut Context<Self>) {
        if self.selected.as_ref() == Some(&id) && self.details.is_some() {
            return;
        }
        self.selected = Some(id.clone());
        self.details = None;
        let Some(docker) = self.state.read(cx).hub.docker() else { return };
        self._load = Some(cx.spawn(async move |this, cx| {
            let i = id.clone();
            let r = containerui_core::run(async move { api::inspect_image(&docker, &i).await }).await;
            let _ = this.update(cx, |this, cx| {
                if this.selected.as_ref() == Some(&id) {
                    this.details = Some(r.map_err(|e| e.to_string()));
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    fn open_pull(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.pull.clone();
        let state = self.state.clone();
        input.update(cx, |i, cx| i.set_value("", window, cx));
        window.open_dialog(cx, move |dialog, _, _| {
            let (input, state) = (input.clone(), state.clone());
            dialog
                .title("Pull an image")
                .w(px(440.))
                .child(v_flex().gap(px(6.)).child(ui::muted("Name and tag, from Docker Hub or another registry.")).child(Input::new(&input)))
                .button_props(gpui_kit::component::dialog::DialogButtonProps::default().ok_text("Pull").show_cancel(true))
                .on_ok(move |_, _, cx| {
                    let r = input.read(cx).value().trim().to_string();
                    if r.is_empty() {
                        return false;
                    }
                    state.update(cx, |s, cx| pull(s, r, cx));
                    true
                })
        });
        self.pull.update(cx, |i, cx| i.focus(window, cx));
    }

    fn render_details(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let image = self.selected.as_ref().and_then(|id| s.images.iter().find(|i| &i.id == id)).cloned();
        let Some(image) = image else {
            return ui::empty("No image selected", Some("Pick an image to see its details.".into())).into_any_element();
        };
        let users: Vec<_> = s.containers_using_image(&image.id).into_iter().cloned().collect();
        let reference = if image.is_dangling() { image.id.clone() } else { image.reference() };
        let busy = s.busy.contains(&format!("pull:{reference}"));
        let details = match &self.details {
            Some(Ok(d)) => Some(d.clone()),
            _ => None,
        };
        let subtitle = {
            let mut parts = vec![];
            if let Some(d) = &details
                && !d.platform.is_empty() {
                    parts.push(d.platform.clone());
                }
            parts.push(format_size(image.size));
            if let Some(t) = image.created {
                parts.push(format!("created {}", relative_time(t)));
            }
            parts.join(" · ")
        };
        let (st1, st2) = (self.state.clone(), self.state.clone());
        let (r1, r2, r3) = (reference.clone(), reference.clone(), reference.clone());
        let id = image.id.clone();
        let dangling = image.is_dangling();
        let section = |t: &'static str| div().pt(px(16.)).pb(px(6.)).child(ui::caps(t));

        v_flex()
            .id("image-details")
            .size_full()
            .overflow_y_scroll()
            .p(px(16.))
            .gap(px(4.))
            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(if dangling { format!("<untagged> {}", image.short_id()) } else { reference.clone() }))
            .child(ui::muted(subtitle).text_size(px(12.)))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .pt(px(10.))
                    .child(Button::new("img-run").primary().small().icon(ui::icon(IconName::Play)).label("Run container").disabled(dangling).on_click(cx.listener(
                        move |_, _, _, cx| cx.emit(Nav::Run(RunPrefill { image: Some(r1.clone()), name: None })),
                    )))
                    .child(Button::new("img-pull").outline().small().icon(ui::icon(IconName::Download)).label("Pull latest").loading(busy).disabled(dangling).on_click(
                        move |_, _, cx| st1.update(cx, |s, cx| pull(s, r2.clone(), cx)),
                    ))
                    .child(ui::icon_button("img-copy", IconName::Copy, "Copy image ID").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(id.clone()))))
                    .child(ui::icon_button("img-del", IconName::Trash, "Delete").on_click(move |_, w, cx| delete(&st2, r3.clone(), w, cx))),
            )
            .child(section("DETAILS"))
            .child(ui::details(
                vec![
                    ("Image ID", ui::mono_value(image.short_id(), cx)),
                    ("Entrypoint", ui::mono_value(details.as_ref().and_then(|d| d.entrypoint.clone()).unwrap_or_else(|| "—".into()), cx)),
                    ("Command", ui::mono_value(details.as_ref().and_then(|d| d.command.clone()).unwrap_or_else(|| "—".into()), cx)),
                    (
                        "Ports",
                        ui::mono_value(details.as_ref().map(|d| if d.exposed_ports.is_empty() { "—".into() } else { d.exposed_ports.join(", ") }).unwrap_or_default(), cx),
                    ),
                    ("Created", ui::text_value(image.created.map(short_time).unwrap_or_else(|| "—".into()))),
                ],
                90.,
            ))
            .when_some(self.details.as_ref().and_then(|d| d.as_ref().err()).cloned(), |d, e| d.child(div().pt(px(8.)).text_color(Palette::red_text()).child(e)))
            .child(section("USED BY"))
            .when(users.is_empty(), |d| d.child(ui::muted("No containers use this image.")))
            .children(users.into_iter().map(|c| {
                let id = c.id.clone();
                h_flex()
                    .id(SharedString::from(format!("user-{}", c.id)))
                    .gap(px(8.))
                    .p(px(8.))
                    .mb(px(4.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(Palette::divider())
                    .cursor_pointer()
                    .hover(|s| s.bg(Palette::hover()))
                    .child(ui::dot(ui::state_color(c.state), 8.))
                    .child(div().flex_1().truncate().child(c.name.clone()))
                    .child(ui::chip(c.state_label(), c.state))
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Nav::OpenContainer(id.clone(), None))))
            }))
            .when_some(details.filter(|d| !d.env.is_empty()), |el, d| {
                el.child(section("ENVIRONMENT")).children(d.env.into_iter().map(|(k, v)| {
                    let shown = if is_secret_name(&k) { mask_value(&k, &v) } else { v };
                    v_flex()
                        .py(px(3.))
                        .child(ui::mono(k, cx).text_color(Palette::accent()))
                        .child(ui::mono(shown, cx).text_color(Palette::text2()))
                }))
            })
            .into_any_element()
    }
}

impl Render for ImagesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let mut unique = std::collections::HashSet::new();
        let count = s.images.iter().filter(|i| unique.insert(i.id.clone())).count();
        let unused = s.images.iter().filter(|i| s.containers_using_image(&i.id).is_empty()).count();
        let summary = format!("{count} images · {}", format_size(s.images_size()));
        let busy = s.busy.contains("prune-images");
        let state = self.state.clone();
        h_flex()
            .size_full()
            .bg(Palette::editor())
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(
                        ui::page_header("Images", summary)
                            .child(Button::new("pull").outline().small().icon(ui::icon(IconName::Download)).label("Pull…").on_click(cx.listener(|this, _, w, cx| this.open_pull(w, cx))))
                            .child(
                                Button::new("prune-images")
                                    .outline()
                                    .small()
                                    .icon(ui::icon(IconName::Trash))
                                    .label("Remove unused")
                                    .loading(busy)
                                    .disabled(unused == 0)
                                    .on_click(move |_, w, cx| {
                                        let s2 = state.clone();
                                        confirm(&state, "Remove unused images?", "Images no container uses are deleted. They can be pulled again.", "Remove", w, cx, move |_, cx| {
                                            s2.update(cx, |s, cx| {
                                                s.perform("prune-images", "Couldn't remove unused images", |d| async move {
                                                    let freed = api::prune_images(&d, true).await?;
                                                    Ok(Some(format!("Removed unused images and freed {}.", format_size(freed))))
                                                }, cx)
                                            })
                                        });
                                    }),
                            ),
                    )
                    .child(div().flex_1().min_h_0().px(px(12.)).pb(px(12.)).child(DataTable::new(&self.table).with_size(px(46.)))),
            )
            .child(div().w(px(360.)).flex_none().h_full().bg(Palette::panel()).border_l_1().border_color(Palette::border()).child(self.render_details(cx)))
    }
}
