//! What ContainerUI is doing, and what happened while it was open.

use gpui_kit::component::button::Button;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{Sizable as _, Size, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::state::{AppState, Job, Tone};
use crate::theme::Palette;
use crate::ui;

pub struct ActivityPage {
    state: Entity<AppState>,
    _subs: Vec<Subscription>,
}

impl ActivityPage {
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        let subs = vec![cx.observe(&state, |_, _, cx| cx.notify())];
        Self { state, _subs: subs }
    }
}

fn job_row(job: &Job, animate: bool) -> Div {
    let bar = Progress::new(("job-bar", job.id as usize)).with_size(Size::Size(px(4.))).color(Palette::accent());
    v_flex()
        .flex_none()
        .gap(px(6.))
        .py(px(10.))
        .border_b_1()
        .border_color(Palette::divider())
        .child(
            h_flex()
                .gap(px(12.))
                .child(div().flex_1().min_w_0().truncate().child(job.title.clone()))
                .child(ui::muted(job.progress.map(|p| format!("{}%", (p * 100.).floor() as i64)).unwrap_or_default())),
        )
        // An endless bar keeps redrawing, so it is left out while nobody can see it.
        .when(animate || job.progress.is_some(), |d| {
            d.child(match job.progress {
                Some(p) => bar.value(p * 100.),
                None => bar.loading(true),
            })
        })
        .when(!job.detail.is_empty(), |d| d.child(ui::hint(job.detail.clone())))
}

impl Render for ActivityPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let animate = s.on_screen();
        let today = chrono::Local::now().date_naive();
        let idle = s.jobs.is_empty() && s.activity.is_empty();
        ui::page("activity-page").child(
            v_flex()
                .flex_none()
                .max_w(px(780.))
                .child(
                    h_flex().pb(px(10.)).child(ui::title("Activity").flex_1()).when(!s.activity.is_empty(), |d| {
                        d.child(Button::new("clear").outline().label("Clear").on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.clear_activity(cx)))))
                    }),
                )
                .when(idle, |d| d.child(ui::muted("Nothing is going on.")))
                .when(!s.jobs.is_empty(), |d| d.child(ui::group_title("Now")).children(s.jobs.iter().map(|j| job_row(j, animate))))
                .when(!s.activity.is_empty(), |d| {
                    d.child(ui::group_title("Earlier").when(!s.jobs.is_empty(), |d| d.mt(px(14.)))).children(s.activity.iter().map(|a| {
                        let color = match a.tone {
                            Tone::Error => Palette::red(),
                            Tone::Warning => Palette::yellow(),
                            Tone::Success => Palette::green(),
                        };
                        let at = a.at.format(if a.at.date_naive() == today { "%H:%M" } else { "%b %d %H:%M" }).to_string();
                        h_flex()
                            .flex_none()
                            .items_start()
                            .gap(px(12.))
                            .py(px(11.))
                            .border_b_1()
                            .border_color(Palette::divider())
                            .child(ui::dot(color).mt(px(6.)))
                            .child(div().flex_1().min_w_0().child(a.message.clone()))
                            .child(div().flex_none().text_color(Palette::muted()).child(at))
                    }))
                }),
        )
    }
}
