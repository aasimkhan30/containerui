//! Images: the explorer's menu for one, the pull dialog, and the page an image opens in.

use containerui_core::api;
use containerui_core::model::{Image, ImageDetails};
use containerui_core::util::{format_size, is_secret_name, mask_value, relative_time, short_time};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogButtonProps;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::confirm::confirm;
use crate::nav::{Nav, Navigate, RunPrefill};
use crate::state::AppState;
use crate::theme::Palette;
use crate::ui;

/// What to call an image: its reference, or its short ID when it has no tag.
pub fn label(image: &Image) -> String {
    if image.is_dangling() { image.short_id() } else { image.reference() }
}

/// What an image is pulled, run and deleted by.
fn reference(image: &Image) -> String {
    if image.is_dangling() { image.id.clone() } else { image.reference() }
}

/// The actions for one image, shown on its explorer row.
pub fn menu(state: Entity<AppState>, nav: Navigate, image: Image, menu: PopupMenu) -> PopupMenu {
    let reference = reference(&image);
    let (r1, r2, r3) = (reference.clone(), reference.clone(), reference);
    let (s1, s2) = (state.clone(), state);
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

pub fn pull(s: &mut AppState, reference: String, cx: &mut Context<AppState>) {
    let key = format!("pull:{reference}");
    s.perform_tracked(key, format!("Pulling {reference}"), format!("Couldn't pull {reference}"), move |d, progress| async move {
        api::pull_image(&d, &reference, move |p| progress.set(p.summary(), p.fraction())).await?;
        Ok(Some(format!("Pulled {reference}.")))
    }, cx);
}

fn delete(state: &Entity<AppState>, reference: String, window: &mut Window, cx: &mut App) {
    let s = state.clone();
    confirm(state, format!("Delete {reference}?"), "Containers made from it must be deleted first.", "Delete", window, cx, move |_, cx| {
        let r = reference.clone();
        s.update(cx, |s, cx| {
            s.perform(format!("image:{r}"), format!("Deleting {r}"), format!("Couldn't delete {r}"), move |d| async move {
                api::remove_image(&d, &r, false).await?;
                Ok(Some(format!("Deleted {r}.")))
            }, cx)
        });
    });
}

/// Asks for an image name and pulls it.
pub fn open_pull(state: &Entity<AppState>, window: &mut Window, cx: &mut App) {
    let input = cx.new(|cx| InputState::new(window, cx).placeholder("Image, such as nginx:latest"));
    let state = state.clone();
    let focus = input.clone();
    window.open_dialog(cx, move |dialog, _, _| {
        let (input, state) = (input.clone(), state.clone());
        dialog
            .title("Pull an image")
            .w(px(440.))
            .child(v_flex().gap(px(6.)).child(ui::muted("Name and tag, from Docker Hub or another registry.")).child(Input::new(&input)))
            .button_props(DialogButtonProps::default().ok_text("Pull").show_cancel(true))
            .on_ok(move |_, _, cx| {
                let r = input.read(cx).value().trim().to_string();
                if r.is_empty() {
                    return false;
                }
                state.update(cx, |s, cx| pull(s, r, cx));
                true
            })
    });
    focus.update(cx, |i, cx| i.focus(window, cx));
}

/// The tab an image opens in: what it runs, which containers use it, and its environment.
pub struct ImagePage {
    state: Entity<AppState>,
    id: String,
    /// The image's name when the page opened, for the tab once the image is gone.
    name: String,
    details: Option<Result<ImageDetails, String>>,
    _load: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Nav> for ImagePage {}

impl ImagePage {
    pub fn new(state: Entity<AppState>, id: String, cx: &mut Context<Self>) -> Self {
        let name = state.read(cx).images.iter().find(|i| i.id == id).map(label).unwrap_or_else(|| id.chars().take(12).collect());
        let subs = vec![cx.observe(&state, |_, _, cx| cx.notify())];
        let mut this = Self { state, id, name, details: None, _load: None, _subs: subs };
        this.load(cx);
        this
    }

    pub fn name(&self) -> String {
        self.name.clone()
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(docker) = self.state.read(cx).hub.docker() else { return };
        let id = self.id.clone();
        self._load = Some(cx.spawn(async move |this, cx| {
            let r = containerui_core::run(async move { api::inspect_image(&docker, &id).await }).await;
            let _ = this.update(cx, |this, cx| {
                this.details = Some(r.map_err(|e| e.to_string()));
                cx.notify();
            });
        }));
    }
}

impl Render for ImagePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let Some(image) = s.images.iter().find(|i| i.id == self.id).cloned() else {
            return ui::empty("This image was deleted", Some(format!("{} is no longer on this engine.", self.name).into())).into_any_element();
        };
        let users: Vec<_> = s.containers_using_image(&image.id).into_iter().cloned().collect();
        let reference = reference(&image);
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
        let (r1, r2, r3) = (reference.clone(), reference.clone(), reference);
        let id = image.id.clone();
        let dangling = image.is_dangling();

        ui::detail_page("image-page")
            .child(ui::detail_title(if dangling { format!("<untagged> {}", image.short_id()) } else { image.reference() }))
            .child(ui::muted(subtitle))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .pt(px(12.))
                    .child(Button::new("img-run").primary().small().icon(ui::icon(IconName::Play)).label("Run container").disabled(dangling).on_click(cx.listener(
                        move |_, _, _, cx| cx.emit(Nav::Run(RunPrefill { image: Some(r1.clone()), name: None })),
                    )))
                    .child(Button::new("img-pull").outline().small().icon(ui::icon(IconName::Download)).label("Pull latest").loading(busy).disabled(dangling).on_click(
                        move |_, _, cx| st1.update(cx, |s, cx| pull(s, r2.clone(), cx)),
                    ))
                    .child(ui::icon_button("img-copy", IconName::Copy, "Copy image ID").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(id.clone()))))
                    .child(ui::icon_button("img-del", IconName::Trash, "Delete").on_click(move |_, w, cx| delete(&st2, r3.clone(), w, cx))),
            )
            .child(ui::detail_section("DETAILS"))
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
                110.,
            ))
            .when_some(self.details.as_ref().and_then(|d| d.as_ref().err()).cloned(), |d, e| d.child(div().pt(px(8.)).text_color(Palette::red_text()).child(e)))
            .child(ui::detail_section("USED BY"))
            .when(users.is_empty(), |d| d.child(ui::muted("No containers use this image.")))
            .children(users.into_iter().map(|c| {
                let id = c.id.clone();
                ui::container_link(SharedString::from(format!("user-{}", c.id)), &c).on_click(cx.listener(move |_, _, _, cx| cx.emit(Nav::OpenContainer(id.clone(), None))))
            }))
            .when_some(details.filter(|d| !d.env.is_empty()), |el, d| {
                el.child(ui::detail_section("ENVIRONMENT")).children(d.env.into_iter().map(|(k, v)| {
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
