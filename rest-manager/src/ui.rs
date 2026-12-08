//! The small parts every screen is made of: icons, buttons, badges, checkboxes, tooltips.

// Shared with trnzt-admin as it is: not every part is used here.
#![allow(dead_code)]

use crate::selectable::selectable;
use crate::theme::{self, Theme};
use gpui::{
    Animation, AnimationExt, AnyView, App, Context, Div, FontWeight, Hsla, Render, SharedString, Stateful, Svg,
    Transformation, Window, div, percentage, prelude::*, px, svg,
};
use std::time::Duration;

/// The look, where a part cannot be handed it (tooltips are built by GPUI).
pub struct Look(pub Theme);
impl gpui::Global for Look {}

pub fn icon(name: &'static str, size: f32, color: Hsla) -> Svg {
    svg().path(format!("icons/{name}.svg")).flex_none().size(px(size)).text_color(color)
}

/// An icon that turns while something loads.
pub fn spinning(name: &'static str, size: f32, color: Hsla, key: impl Into<SharedString>) -> impl IntoElement {
    icon(name, size, color).with_animation(
        gpui::ElementId::Name(key.into()),
        Animation::new(Duration::from_millis(900)).repeat(),
        |icon, delta| icon.with_transformation(Transformation::rotate(percentage(delta))),
    )
}

/// What a colour says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Accent,
    Success,
    Warning,
    Error,
}

impl Tone {
    pub fn text(self, t: &Theme) -> Hsla {
        match self {
            Tone::Neutral => t.muted,
            Tone::Accent => t.accent,
            Tone::Success => t.success,
            Tone::Warning => t.warning,
            Tone::Error => t.error,
        }
    }

    pub fn background(self, t: &Theme) -> Hsla {
        match self {
            Tone::Neutral => t.element_hover,
            Tone::Accent => t.info_background,
            Tone::Success => t.success_background,
            Tone::Warning => t.warning_background,
            Tone::Error => t.error_background,
        }
    }
}

/// A status word in a tinted pill.
pub fn badge(text: impl Into<SharedString>, tone: Tone, t: &Theme) -> Div {
    div()
        .flex_none()
        .px(px(6.))
        .h(px(18.))
        .flex()
        .items_center()
        .rounded(px(theme::RADIUS))
        .bg(tone.background(t))
        .text_color(tone.text(t))
        .text_size(px(theme::TINY))
        .whitespace_nowrap()
        .child(text.into())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The one main action: filled with the accent.
    Primary,
    /// An action: a bordered button.
    Default,
    /// Only its label until the pointer is over it.
    Ghost,
    /// A destructive main action.
    Danger,
}

/// A button. Add an icon with [`with_icon`] and the click with `.on_click`.
pub fn button(id: impl Into<SharedString>, label: impl Into<SharedString>, kind: Kind, t: &Theme) -> Stateful<Div> {
    let t = *t;
    let base = div()
        .id(gpui::ElementId::Name(id.into()))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .h(px(theme::CONTROL))
        .px(px(10.))
        .rounded(px(theme::RADIUS))
        .text_size(px(theme::TEXT))
        .whitespace_nowrap()
        .cursor_pointer()
        .child(label.into());
    match kind {
        Kind::Primary => base
            .bg(t.accent)
            .text_color(t.on_accent)
            .font_weight(FontWeight::SEMIBOLD)
            .hover(|s| s.opacity(0.9))
            .active(|s| s.opacity(0.8)),
        Kind::Danger => base
            .bg(t.error)
            .text_color(t.on_accent)
            .font_weight(FontWeight::SEMIBOLD)
            .hover(|s| s.opacity(0.9))
            .active(|s| s.opacity(0.8)),
        Kind::Default => base
            .bg(t.element)
            .border_1()
            .border_color(t.border)
            .text_color(t.text)
            .hover(move |s| s.bg(t.element_hover))
            .active(move |s| s.bg(t.element_selected)),
        Kind::Ghost => base
            .text_color(t.muted)
            .hover(move |s| s.bg(t.element_hover).text_color(t.text))
            .active(move |s| s.bg(t.element_selected)),
    }
}

/// A button that cannot be pressed now.
pub fn disabled(button: Stateful<Div>) -> Stateful<Div> {
    button.opacity(0.45).cursor_default()
}

/// A square button with only an icon, and a tooltip saying what it does.
pub fn icon_button(
    id: impl Into<SharedString>,
    name: &'static str,
    tooltip: impl Into<SharedString>,
    tone: Tone,
    t: &Theme,
) -> Stateful<Div> {
    let t = *t;
    let color = if tone == Tone::Neutral { t.muted } else { tone.text(&t) };
    div()
        .id(gpui::ElementId::Name(id.into()))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(22.))
        .rounded(px(theme::RADIUS))
        .cursor_pointer()
        .hover(move |s| s.bg(t.element_hover))
        .active(move |s| s.bg(t.element_selected))
        .child(icon(name, 14., color))
        .tooltip(tip(tooltip))
}

/// A checkbox with its label; the click is the caller's.
pub fn checkbox(id: impl Into<SharedString>, checked: bool, label: impl Into<SharedString>, t: &Theme) -> Stateful<Div> {
    let t = *t;
    let mark = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(14.))
        .rounded(px(3.))
        .border_1()
        .border_color(if checked { t.accent } else { t.border })
        .bg(if checked { t.accent } else { t.element })
        .when(checked, |d| d.child(icon("check", 11., t.on_accent)));
    div()
        .id(gpui::ElementId::Name(id.into()))
        .flex()
        .items_center()
        .gap(px(7.))
        .min_h(px(22.))
        .cursor_pointer()
        .text_size(px(theme::TEXT))
        .text_color(t.text)
        .child(mark)
        .child(div().child(label.into()))
}

/// The tooltip Zed shows: a small panel with one line.
struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.try_global::<Look>().map_or_else(Theme::dark, |look| look.0);
        div().pt(px(6.)).pl(px(2.)).child(
            div()
                .max_w(px(420.))
                .px(px(8.))
                .py(px(4.))
                .rounded(px(theme::RADIUS))
                .bg(t.surface)
                .border_1()
                .border_color(t.border)
                .shadow_md()
                .font_family(theme::FONT)
                .text_size(px(theme::SMALL))
                .text_color(t.text)
                .child(self.0.clone()),
        )
    }
}

/// A tooltip with this text, for `.tooltip(...)`.
pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text: SharedString = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

/// A message across the page: an error with what to do, a warning before something destructive.
pub fn banner(text: impl Into<SharedString>, tone: Tone, t: &Theme) -> Div {
    let name = match tone {
        Tone::Error | Tone::Warning => "alert",
        Tone::Success => "check",
        _ => "info",
    };
    div()
        .flex()
        .items_start()
        .gap(px(8.))
        .px(px(10.))
        .py(px(7.))
        .rounded(px(theme::RADIUS))
        .bg(tone.background(t))
        .border_1()
        .border_color(tone.text(t).opacity(0.35))
        .text_size(px(theme::SMALL))
        .text_color(t.text)
        .child(div().pt(px(1.)).child(icon(name, 14., tone.text(t))))
        .child({
            let text = text.into();
            div().flex_1().min_w_0().child(selectable(SharedString::from(format!("banner:{text}")), text, t.selection))
        })
}

/// What a page shows instead of a list: nothing loaded, nothing found.
pub fn empty(name: &'static str, title: impl Into<SharedString>, detail: impl Into<SharedString>, t: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .py(px(40.))
        .child(icon(name, 22., t.placeholder))
        .child(div().text_size(px(theme::TEXT)).text_color(t.muted).child(title.into()))
        .child(div().text_size(px(theme::SMALL)).text_color(t.placeholder).child(detail.into()))
}

/// A key hint, as Zed draws them beside a command.
pub fn keys(text: impl Into<SharedString>, t: &Theme) -> Div {
    div().text_size(px(theme::TINY)).text_color(t.placeholder).font_family(theme::MONO).child(text.into())
}

/// A small caption above a group: the sidebar's sections, a dialog's headings.
pub fn caption(text: impl Into<SharedString>, t: &Theme) -> Div {
    div()
        .text_size(px(theme::TINY))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.placeholder)
        .child(SharedString::from(text.into().to_uppercase()))
}
