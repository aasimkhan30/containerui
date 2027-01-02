//! Images: the menu for one, the download dialog, and the page an image opens in.

use containerui_core::api;
use containerui_core::model::{Image, ImageDetails, Key};
use containerui_core::util::{format_size, is_secret_name, mask_value, relative_time, short_image, short_time};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogButtonProps;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{Disableable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::confirm::confirm;
use crate::nav::{Nav, Navigate, RunPrefill, Section};
use crate::state::AppState;
use crate::theme::Palette;
use crate::ui;

/// What to call an image: its reference, or its short ID when it has no tag.
pub fn label(image: &Image) -> String {
    if image.is_dangling() { image.short_id() } else { short_image(&image.reference()).to_string() }
}

/// What an image is pulled, run and deleted by.
fn reference(image: &Image) -> String {
    if image.is_dangling() { image.id.clone() } else { image.reference() }
}

fn run_prefill(image: &Image) -> RunPrefill {
    RunPrefill { image: Some(image.reference()), name: None, engine: Some(image.engine.clone()) }
}

/// What is busy while an image is downloaded.
fn pull_key(engine: &str, reference: &str) -> Key {
    Key::new(engine, format!("pull:{reference}"))
}

/// The actions for one image.
pub fn menu(state: Entity<AppState>, nav: Navigate, image: Image, menu: PopupMenu) -> PopupMenu {
    let (run, reference, engine) = (run_prefill(&image), reference(&image), image.engine.clone());
    let (s1, s2, r2) = (state.clone(), state, reference.clone());
    let (id, dangling) = (image.id.clone(), image.is_dangling());
    menu.item(PopupMenuItem::new("Run").icon(ui::icon(IconName::Play)).disabled(dangling).on_click(move |_, w, cx| nav(Nav::Run(run.clone()), w, cx)))
        .item(PopupMenuItem::new("Download again").icon(ui::icon(IconName::Download)).disabled(dangling).on_click(move |_, _, cx| {
            s1.update(cx, |s, cx| pull(s, &engine, reference.clone(), cx))
        }))
        .item(PopupMenuItem::new("Copy ID").icon(ui::icon(IconName::Copy)).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(id.clone()))))
        .separator()
        .item(PopupMenuItem::new("Delete").icon(ui::icon(IconName::Trash)).danger().on_click(move |_, w, cx| delete(&s2, &image, r2.clone(), w, cx)))
}

pub fn pull(s: &mut AppState, engine: &str, reference: String, cx: &mut Context<AppState>) {
    let name = short_image(&reference).to_string();
    s.perform_tracked(pull_key(engine, &reference), format!("Downloading {name}"), format!("Couldn't download {name}"), move |d, progress| async move {
        api::pull_image(&d, &reference, move |p| progress.set(p.summary(), p.fraction())).await?;
        Ok(Some(format!("Downloaded {name}.")))
    }, cx);
}

fn delete(state: &Entity<AppState>, image: &Image, reference: String, window: &mut Window, cx: &mut App) {
    let (s, key, name) = (state.clone(), image.key(), label(image));
    confirm(state, format!("Delete {name}?"), "Containers made from it must be deleted first.", "Delete", window, cx, move |_, cx| {
        let (r, n) = (reference.clone(), name.clone());
        s.update(cx, |s, cx| {
            s.perform(key.clone(), format!("Deleting {n}"), format!("Couldn't delete {n}"), move |d| async move {
                api::remove_image(&d, &r, false).await?;
                Ok(Some(format!("{n} deleted.")))
            }, cx)
        });
    });
}

/// Asks for an image name, and for the engine when several are running, and downloads it.
pub fn open_pull(state: &Entity<AppState>, engine: Option<String>, window: &mut Window, cx: &mut App) {
    let Some(engine) = ui::dialog_engine(state, engine, cx) else { return };
    let input = cx.new(|cx| InputState::new(window, cx).placeholder("Such as nginx:latest"));
    let state = state.clone();
    let focus = input.clone();
    window.open_dialog(cx, move |dialog, _, cx| {
        let (input, state, engine) = (input.clone(), state.clone(), engine.clone());
        dialog
            .title("Download an image")
            .w(px(460.))
            .child(
                v_flex()
                    .gap(px(12.))
                    .child(Input::new(&input).aria_label("Image"))
                    .children(ui::engine_choice(&state, &engine, cx)),
            )
            .button_props(DialogButtonProps::default().ok_text("Download").show_cancel(true))
            .on_ok(move |_, _, cx| {
                let r = input.read(cx).value().trim().to_string();
                if r.is_empty() {
                    return false;
                }
                let engine = engine.read(cx).clone();
                state.update(cx, |s, cx| pull(s, &engine, r, cx));
                true
            })
    });
    focus.update(cx, |i, cx| i.focus(window, cx));
}

/// The page an image opens in: what it runs, which containers use it, and its environment.
pub struct ImagePage {
    state: Entity<AppState>,
    key: Key,
    /// The image's name when the page opened, for when the image is gone.
    name: String,
    details: Option<Result<ImageDetails, String>>,
    _load: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Nav> for ImagePage {}

impl ImagePage {
    pub fn new(state: Entity<AppState>, key: Key, cx: &mut Context<Self>) -> Self {
        let name = state.read(cx).images.iter().find(|i| i.key() == key).map(label).unwrap_or_else(|| key.id.chars().take(12).collect());
        let subs = vec![cx.observe(&state, |_, _, cx| cx.notify())];
        let mut this = Self { state, key, name, details: None, _load: None, _subs: subs };
        this.load(cx);
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(docker) = self.state.read(cx).hub.docker(&self.key.engine) else { return };
        let id = self.key.id.clone();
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
        let back = ui::back_link(Section::Images.label()).on_click(cx.listener(|_, _, _, cx| cx.emit(Nav::List(Section::Images))));
        let s = self.state.read(cx);
        let Some(image) = s.images.iter().find(|i| i.key() == self.key).cloned() else {
            return ui::page("image-page").child(back).child(ui::gone(s, &self.key.engine, &self.name)).into_any_element();
        };
        let users: Vec<_> = s.containers_using_image(&self.key).into_iter().cloned().collect();
        let reference = reference(&image);
        let busy = s.is_busy(&pull_key(&image.engine, &reference));
        let engine = s.engine_name(&image.engine);
        let details = self.details.as_ref().and_then(|d| d.as_ref().ok()).cloned();
        let about = {
            let mut parts = vec![format_size(image.size), format!("on {engine}")];
            if let Some(t) = image.created {
                parts.push(format!("made {}", relative_time(t)));
            }
            parts.join(", ")
        };
        let (st1, st2, img) = (self.state.clone(), self.state.clone(), image.clone());
        let (r2, r3, run) = (reference.clone(), reference, run_prefill(&image));
        let dangling = image.is_dangling();
        let mut rows = vec![("ID", ui::mono_value(image.short_id(), cx))];
        if let Some(d) = &details {
            if let Some(c) = &d.entrypoint {
                rows.push(("Entrypoint", ui::mono_value(c.clone(), cx)));
            }
            if let Some(c) = &d.command {
                rows.push(("Command", ui::mono_value(c.clone(), cx)));
            }
            if !d.exposed_ports.is_empty() {
                rows.push(("Ports", ui::text_value(d.exposed_ports.join(", "))));
            }
            if !d.platform.is_empty() {
                rows.push(("Platform", ui::text_value(d.platform.clone())));
            }
        }
        if let Some(t) = image.created {
            rows.push(("Made", ui::text_value(short_time(t))));
        }

        ui::page("image-page")
            .child(back)
            .child(
                h_flex()
                    .flex_none()
                    .gap(px(8.))
                    .child(v_flex().flex_1().min_w_0().gap(px(2.)).child(ui::title(label(&image))).child(ui::muted(about)))
                    .child(Button::new("img-run").primary().label("Run").disabled(dangling).on_click(cx.listener(move |_, _, _, cx| cx.emit(Nav::Run(run.clone())))))
                    .child(Button::new("img-pull").outline().label("Download again").loading(busy).disabled(dangling || busy).on_click(move |_, _, cx| {
                        st1.update(cx, |s, cx| pull(s, &img.engine, r2.clone(), cx))
                    }))
                    .child(Button::new("img-del").outline().label("Delete").on_click(move |_, w, cx| delete(&st2, &image, r3.clone(), w, cx))),
            )
            .child(div().flex_none().pt(px(24.)).child(ui::details(rows, 110.)))
            .when_some(self.details.as_ref().and_then(|d| d.as_ref().err()).cloned(), |d, e| d.child(div().pt(px(8.)).text_color(Palette::red_text()).child(e)))
            .child(ui::section("Used by"))
            .when(users.is_empty(), |d| d.child(ui::muted("No containers.")))
            .children(users.into_iter().map(|c| {
                let key = c.key();
                ui::container_link(ui::key_id("user", &key), Some(&c), c.name.clone(), c.state_label())
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Nav::OpenContainer(key.clone(), None))))
            }))
            .when_some(details.filter(|d| !d.env.is_empty()), |el, d| {
                el.child(ui::section("Variables")).children(d.env.into_iter().map(|(k, v)| {
                    let shown = if is_secret_name(&k) { mask_value(&k, &v) } else { v };
                    ui::pair(k, shown, cx)
                }))
            })
            .into_any_element()
    }
}
