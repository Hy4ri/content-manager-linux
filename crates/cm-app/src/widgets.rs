//! Shared Paddock Editorial UI primitives.

use std::path::PathBuf;
use std::sync::Arc;

use ac_core::ai_line::RacingLine;

use gpui::{
    AnyElement, Bounds, BoxShadow, Div, ElementId, FontWeight, Hsla, ObjectFit, PathBuilder,
    ScrollHandle, SharedString, Stateful, canvas, div, fill, img, linear_color_stop,
    linear_gradient, point, prelude::*, px, size, transparent_black,
};

use crate::icons;
use crate::theme;

/// Emitted by child views when the user clicks an inline sub-tab pill inside a page header.
pub struct SwitchSubTab(pub usize);

/// Semantic badge tone for status pills and category tags.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BadgeTone {
    Neutral,
    Ok,
    Warn,
    Accent,
}

/// A fixed-height frame that always shows the whole image, centered.
///
/// GPUI's `img` derives its size from the image aspect ratio, so a
/// `size_full` image in a wide box grows faster than the box and the bottom
/// is clipped. Pinning the image height and capping its width avoids that;
/// `Contain` letterboxes when the width cap kicks in. Callers set the width.
pub fn picture(path: Option<PathBuf>, height: f32) -> Div {
    div()
        .h(px(height))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .rounded(px(theme::RADIUS_SM))
        .when(path.is_none(), |d| d.bg(theme::input_bg()))
        .when_some(path, |d, p| {
            d.child(
                img(p)
                    .h(px(height))
                    .max_w_full()
                    .rounded(px(theme::RADIUS_SM))
                    .object_fit(ObjectFit::Contain),
            )
        })
}

/// Square track map: the AI racing line drawn as a vector, or `outline.png` when unavailable.
pub fn track_map(line: Option<Arc<RacingLine>>, outline: Option<PathBuf>, side: f32) -> Div {
    let Some(line) = line else {
        return picture(outline, side).w(px(side));
    };
    div()
        .size(px(side))
        .flex_shrink_0()
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let pad = 6.;
                    let span = f32::from(bounds.size.width.min(bounds.size.height)) - 2. * pad;
                    let at = |p: &[f32; 2]| {
                        point(
                            bounds.origin.x + px(pad + p[0] * span),
                            bounds.origin.y + px(pad + p[1] * span),
                        )
                    };
                    let mut path = PathBuilder::stroke(px(2.5));
                    path.move_to(at(&line.points[0]));
                    for p in &line.points[1..] {
                        path.line_to(at(p));
                    }
                    if line.closed {
                        path.close();
                    }
                    if let Ok(path) = path.build() {
                        window.paint_path(path, theme::text());
                    }
                    let start = at(&line.points[0]);
                    let d = px(8.);
                    window.paint_quad(
                        fill(
                            Bounds::new(point(start.x - d / 2., start.y - d / 2.), size(d, d)),
                            theme::accent(),
                        )
                        .corner_radii(d / 2.),
                    );
                },
            )
            .size_full(),
        )
}

/// Two or more mutually exclusive options drawn inside a dark recessed track.
pub fn segmented(items: Vec<Stateful<Div>>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(2.))
        .p(px(3.))
        .rounded(px(theme::RADIUS_SM + 2.))
        .bg(theme::input_bg())
        .border_1()
        .border_color(theme::border())
        .children(
            items
                .into_iter()
                .map(|i| i.into_any_element())
                .collect::<Vec<AnyElement>>(),
        )
}

/// Compact inline controller button cap (e.g. "A", "✕", "LB") for normal surfaces.
pub fn pad_badge(label: &str) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .min_w(px(20.))
        .px_1p5()
        .py_0p5()
        .rounded(px(5.))
        .bg(theme::overlay())
        .border_1()
        .border_color(theme::border_strong())
        .text_xs()
        .font_weight(FontWeight::BOLD)
        .text_color(theme::text())
        .child(label.to_string())
}

/// Compact inline controller button cap for high-contrast primary accent buttons.
pub fn pad_badge_on_accent(label: &str) -> Div {
    let fg: Hsla = theme::on_accent().into();
    div()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .min_w(px(20.))
        .px_1p5()
        .py_0p5()
        .rounded(px(5.))
        .bg(fg.opacity(0.16))
        .border_1()
        .border_color(fg.opacity(0.32))
        .text_xs()
        .font_weight(FontWeight::BOLD)
        .text_color(theme::on_accent())
        .child(label.to_string())
}

pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    button_pad(id, label, None)
}

pub fn button_pad(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    pad_label: Option<&str>,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .min_h(px(theme::MIN_TARGET_H))
        .px_3()
        .py_1()
        .rounded(px(theme::RADIUS_SM))
        .border_1()
        .border_color(theme::border_strong())
        .bg(theme::raised())
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::text())
        .cursor_pointer()
        .hover(|s| s.bg(theme::overlay()))
        .when_some(pad_label, |d, lbl| d.child(pad_badge(lbl)))
        .child(label)
}

/// Secondary button with a leading vector icon.
pub fn button_icon(
    id: impl Into<ElementId>,
    svg_data: &'static [u8],
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    button_icon_pad(id, svg_data, label, None)
}

pub fn button_icon_pad(
    id: impl Into<ElementId>,
    svg_data: &'static [u8],
    label: impl Into<SharedString>,
    pad_label: Option<&str>,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .min_h(px(theme::MIN_TARGET_H))
        .px_3()
        .py_1()
        .rounded(px(theme::RADIUS_SM))
        .border_1()
        .border_color(theme::border_strong())
        .bg(theme::raised())
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::text())
        .cursor_pointer()
        .hover(|s| s.bg(theme::overlay()))
        .when_some(pad_label, |d, lbl| d.child(pad_badge(lbl)))
        .child(icons::icon(svg_data, 14.).text_color(theme::muted()))
        .child(label)
}

/// Compact square icon-only button with an accessible label.
pub fn icon_button(
    id: impl Into<ElementId>,
    svg_data: &'static [u8],
    aria_label: impl Into<SharedString>,
) -> Stateful<Div> {
    icon_button_tinted(id, svg_data, aria_label, theme::text())
}

/// Compact square icon-only button with an explicit SVG tint color.
pub fn icon_button_tinted(
    id: impl Into<ElementId>,
    svg_data: &'static [u8],
    aria_label: impl Into<SharedString>,
    icon_color: gpui::Rgba,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(aria_label.into())
        .size(px(theme::MIN_TARGET_H))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .rounded(px(theme::RADIUS_SM))
        .border_1()
        .border_color(theme::border_strong())
        .bg(theme::raised())
        .text_color(icon_color)
        .cursor_pointer()
        .hover(|s| s.bg(theme::overlay()))
        .child(icons::icon(svg_data, 15.).text_color(icon_color))
}

/// Quiet destructive button: muted at rest, amber only on hover or active confirmation.
pub fn danger_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    confirming: bool,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .flex()
        .items_center()
        .justify_center()
        .gap_1p5()
        .min_h(px(theme::MIN_TARGET_H))
        .px_3()
        .py_1()
        .rounded(px(theme::RADIUS_SM))
        .border_1()
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .when(confirming, |d| {
            d.bg(theme::error_soft())
                .border_color(theme::error())
                .text_color(theme::error())
        })
        .when(!confirming, |d| {
            d.bg(theme::raised())
                .border_color(theme::border())
                .text_color(theme::muted())
                .hover(|s| {
                    s.bg(theme::error_soft())
                        .border_color(theme::error_border())
                        .text_color(theme::error())
                })
        })
        .child(icons::icon(icons::TRASH, 13.).text_color(if confirming {
            theme::error()
        } else {
            theme::muted()
        }))
        .child(label)
}

pub fn primary_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    primary_button_pad(id, label, None)
}

pub fn primary_button_pad(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    pad_label: Option<&str>,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .min_h(px(theme::MIN_TARGET_H))
        .px_5()
        .py_1()
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::accent())
        .text_sm()
        .text_color(theme::on_accent())
        .font_weight(FontWeight::BOLD)
        .shadow(vec![BoxShadow {
            color: theme::cta_shadow().into(),
            offset: point(px(0.), px(3.)),
            blur_radius: px(12.),
            spread_radius: px(0.),
            inset: false,
        }])
        .cursor_pointer()
        .hover(|s| s.bg(theme::accent_hover()))
        .when_some(pad_label, |d, lbl| d.child(pad_badge_on_accent(lbl)))
        .child(label)
}

/// Primary accent button with a leading vector icon (e.g. Play triangle on Go!).
pub fn primary_button_icon(
    id: impl Into<ElementId>,
    svg_data: &'static [u8],
    label: impl Into<SharedString>,
    pad_label: Option<&str>,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .min_h(px(theme::MIN_TARGET_H))
        .px_5()
        .py_1()
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::accent())
        .text_sm()
        .text_color(theme::on_accent())
        .font_weight(FontWeight::BOLD)
        .shadow(vec![BoxShadow {
            color: theme::cta_shadow().into(),
            offset: point(px(0.), px(3.)),
            blur_radius: px(12.),
            spread_radius: px(0.),
            inset: false,
        }])
        .cursor_pointer()
        .hover(|s| s.bg(theme::accent_hover()))
        .when_some(pad_label, |d, lbl| d.child(pad_badge_on_accent(lbl)))
        .child(icons::icon(svg_data, 13.).text_color(theme::on_accent()))
        .child(label)
}

/// Readable disabled primary CTA (replaces low-contrast faded burgundy buttons).
pub fn primary_button_disabled(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .min_h(px(theme::MIN_TARGET_H))
        .px_5()
        .py_1()
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::overlay())
        .border_1()
        .border_color(theme::border())
        .text_sm()
        .text_color(theme::faint())
        .font_weight(FontWeight::SEMIBOLD)
        .child(label)
}

/// Option chip inside `segmented()` or standalone toggle rows.
///
/// Active state uses crisp elevated graphite (`active_pill`) rather than neon pink,
/// reserving the accent strictly for primary CTAs and focus.
pub fn chip(id: impl Into<ElementId>, label: impl Into<SharedString>, active: bool) -> Stateful<Div> {
    let label: SharedString = label.into();
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .flex()
        .items_center()
        .justify_center()
        .min_h(px(28.))
        .px_3()
        .py_1()
        .rounded(px(theme::RADIUS_SM - 1.))
        .text_sm()
        .cursor_pointer()
        .border_1()
        .when(active, |d| {
            d.bg(theme::active_pill())
                .text_color(theme::text())
                .border_color(theme::active_pill_border())
                .font_weight(FontWeight::SEMIBOLD)
                .shadow(vec![BoxShadow {
                    color: theme::shadow().into(),
                    offset: point(px(0.), px(1.)),
                    blur_radius: px(3.),
                    spread_radius: px(0.),
                    inset: false,
                }])
        })
        .when(!active, |d| {
            d.border_color(transparent_black())
                .text_color(theme::muted())
                .hover(|s| s.bg(theme::raised()).text_color(theme::text()))
        })
        .child(label)
}

/// Rounded multi-select filter pill (tinted soft crimson with a check icon when active).
pub fn filter_pill(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .flex()
        .items_center()
        .gap_1p5()
        .min_h(px(30.))
        .px_3()
        .py_1()
        .rounded_full()
        .text_xs()
        .cursor_pointer()
        .border_1()
        .when(active, |d| {
            d.bg(theme::accent_soft())
                .border_color(theme::accent_border())
                .text_color(theme::accent_text())
                .font_weight(FontWeight::SEMIBOLD)
                .child(icons::icon(icons::CHECK, 12.).text_color(theme::accent_text()))
        })
        .when(!active, |d| {
            d.bg(theme::raised())
                .border_color(theme::border())
                .text_color(theme::muted())
                .hover(|s| s.bg(theme::overlay()).text_color(theme::text()))
        })
        .child(label)
}

/// Independent on/off toggle pill with a check mark when enabled (neutral surface, no accent noise).
pub fn check_pill(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .flex()
        .items_center()
        .gap_1p5()
        .min_h(px(32.))
        .px_3()
        .py_1()
        .rounded(px(theme::RADIUS_SM))
        .text_xs()
        .cursor_pointer()
        .border_1()
        .when(checked, |d| {
            d.bg(theme::active_pill())
                .border_color(theme::active_pill_border())
                .text_color(theme::text())
                .font_weight(FontWeight::SEMIBOLD)
                .child(icons::icon(icons::CHECK, 12.).text_color(theme::ok()))
        })
        .when(!checked, |d| {
            d.bg(theme::input_bg())
                .border_color(theme::border())
                .text_color(theme::muted())
                .hover(|s| s.bg(theme::raised()).text_color(theme::text()))
        })
        .child(label)
}

/// Compact semantic pill badge (`Neutral`, `Ok`, `Warn`, `Accent`).
pub fn badge(label: impl Into<SharedString>, tone: BadgeTone) -> Div {
    let (bg, border, fg) = match tone {
        BadgeTone::Neutral => (theme::raised(), theme::border(), theme::muted()),
        BadgeTone::Ok => (theme::ok_soft(), theme::ok_border(), theme::ok()),
        BadgeTone::Warn => (theme::error_soft(), theme::error_border(), theme::error()),
        BadgeTone::Accent => (theme::accent_soft(), theme::accent_border(), theme::accent_text()),
    };
    div()
        .flex()
        .items_center()
        .gap_1()
        .px_2()
        .py_0p5()
        .rounded(px(5.))
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .child(label.into())
}

/// Inline sub-page switcher placed inside a page's unified header row.
pub fn sub_tabs(
    items: Vec<Stateful<Div>>,
    pad_prev: Option<&'static str>,
    pad_next: Option<&'static str>,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .flex_shrink_0()
        .when_some(pad_prev, |d, lbl| d.child(pad_badge(lbl)))
        .child(segmented(items))
        .when_some(pad_next, |d, lbl| d.child(pad_badge(lbl)))
}

pub fn section_title(text: impl Into<SharedString>) -> Div {
    div()
        .text_xs()
        .text_color(theme::muted())
        .font_weight(FontWeight::BOLD)
        .mt_1()
        .child(text.into().to_uppercase())
}

pub fn field(label: impl Into<SharedString>, value: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .py_1p5()
        .border_b_1()
        .border_color(theme::divider())
        .text_sm()
        .child(
            div()
                .flex_shrink_0()
                .text_color(theme::muted())
                .child(label.into()),
        )
        .child(div().text_color(theme::text()).child(value.into()))
}

pub fn panel() -> Div {
    div()
        .bg(theme::surface())
        .rounded(px(theme::RADIUS_MD))
        .border_1()
        .border_color(theme::border())
        .p_3()
}

/// Framed car brand emblem with rounded corners so opaque square badges sit cleanly.
pub fn car_badge(path: PathBuf, side: f32) -> Div {
    div()
        .size(px(side))
        .flex_shrink_0()
        .rounded(px(6.))
        .overflow_hidden()
        .bg(theme::raised())
        .border_1()
        .border_color(theme::border())
        .flex()
        .items_center()
        .justify_center()
        .child(img(path).size_full().object_fit(ObjectFit::Contain))
}

/// Shortens long Proton / SteamLibrary paths for display while preserving the meaningful tail.
pub fn shorten_path(path: &std::path::Path) -> String {
    let raw = path.display().to_string();
    for marker in ["Assetto Corsa/", "assettocorsa/"] {
        if let Some(pos) = raw.find(marker) {
            return format!("…/{}", &raw[pos..]);
        }
    }
    if raw.chars().count() <= 60 {
        return raw;
    }
    let parts: Vec<&str> = raw.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() > 3 {
        format!("…/{}", parts[parts.len() - 3..].join("/"))
    } else {
        raw
    }
}

/// Structured card for grouped setting rows divided by subtle hairlines.
pub fn group_card() -> Div {
    div()
        .bg(theme::surface())
        .rounded(px(theme::RADIUS_MD))
        .border_1()
        .border_color(theme::border())
        .overflow_hidden()
        .flex()
        .flex_col()
}

/// Header strip inside a `group_card()`.
pub fn group_header(title: impl Into<SharedString>, meta: Option<SharedString>) -> Div {
    div()
        .px_4()
        .py_2()
        .border_b_1()
        .border_color(theme::divider())
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .text_color(theme::muted())
                .child(title.into().to_uppercase()),
        )
        .when_some(meta, |d, m| {
            d.child(div().text_xs().text_color(theme::faint()).child(m))
        })
}

/// Recessed dark stat tile used in balanced 2-column spec grids (Garage, Tracks).
pub fn stat_tile(label: impl Into<SharedString>, value: impl Into<SharedString>) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .px_3()
        .py_2p5()
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::input_bg())
        .border_1()
        .border_color(theme::border())
        .flex()
        .flex_col()
        .gap_0p5()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .text_color(theme::muted())
                .child(label.into().to_uppercase()),
        )
        .child(
            div()
                .text_base()
                .font_weight(FontWeight::BOLD)
                .text_color(theme::text())
                .child(value.into()),
        )
}

/// Applies a focus ring to a stateful card while preserving its 1px hairline border at rest.
///
/// Uses a 1px accent border + 1px sharp accent spread shadow (= 2px ring) + soft bloom so
/// border width stays 1px in both states (zero layout shift).
pub fn focus_ring_card(el: Stateful<Div>, focused: bool) -> Stateful<Div> {
    focus_ring_card_bordered(el, focused, theme::border())
}

/// Like `focus_ring_card`, with a custom resting border color (e.g. `theme::active_pill_border()`
/// on a selected row).
pub fn focus_ring_card_bordered(
    el: Stateful<Div>,
    focused: bool,
    rest_border: gpui::Rgba,
) -> Stateful<Div> {
    if focused {
        el.border_1()
            .border_color(theme::accent())
            .shadow(vec![
                BoxShadow {
                    color: theme::accent().into(),
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(0.),
                    spread_radius: px(1.),
                    inset: false,
                },
                BoxShadow {
                    color: theme::focus_glow().into(),
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(8.),
                    spread_radius: px(1.),
                    inset: false,
                },
            ])
    } else {
        el.border_1().border_color(rest_border)
    }
}

/// Applies a focus ring to a stateful div.
///
/// When focused: 2px accent border + subtle glow.
/// When not: transparent 2px border so layout does not shift.
pub fn focus_ring(el: Stateful<Div>, focused: bool) -> Stateful<Div> {
    if focused {
        el.border_2()
            .border_color(theme::accent())
            .shadow(vec![BoxShadow {
                color: theme::focus_glow().into(),
                offset: point(px(0.), px(0.)),
                blur_radius: px(8.),
                spread_radius: px(1.),
                inset: false,
            }])
    } else {
        el.border_2().border_color(transparent_black())
    }
}

/// Renders a subtle rounded keycap badge (e.g. "Enter") with its action label.
pub fn hint(button_label: &str, action: &str) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .child(
            div()
                .px_1p5()
                .py_0p5()
                .rounded(px(5.))
                .bg(theme::raised())
                .border_1()
                .border_color(theme::border_strong())
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .text_color(theme::text())
                .child(button_label.to_string()),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme::muted())
                .child(action.to_string()),
        )
}

/// Unified 48px bottom footer bar presenting input hints on the left and status + primary CTA on the right.
pub fn hint_bar(hints: Vec<Div>, primary: Option<AnyElement>) -> Div {
    let mut left = div().flex().items_center().gap_4().min_w_0().overflow_hidden();
    for hint_el in hints {
        left = left.child(hint_el);
    }

    let mut bar = div()
        .h(px(theme::FOOTER_H))
        .px_5()
        .bg(theme::surface())
        .border_t_1()
        .border_color(theme::border())
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .flex_shrink_0()
        .child(left);

    if let Some(pri) = primary {
        bar = bar.child(pri);
    }

    bar
}

/// Width of the fade + chevron that marks a scrollable edge of `h_scroller`.
const SCROLL_EDGE_W: f32 = 52.;

/// Wraps a horizontally scrolling row so each edge with hidden content fades out and
/// shows a clickable chevron that pages the row one view-width in that direction.
///
/// `bg` is the color behind the row so the fade blends into it.
pub fn h_scroller(
    id: &'static str,
    handle: &ScrollHandle,
    bg: impl Into<Hsla>,
    strip: Stateful<Div>,
) -> Div {
    let bg: Hsla = bg.into();
    let edges = |h: &ScrollHandle| {
        let x = -f32::from(h.offset().x);
        let max = f32::from(h.max_offset().x);
        (x > 1., x < max - 1.)
    };
    let shown = edges(handle);
    let (left, right) = shown;
    let check = handle.clone();
    let edge = |angle: f32, at_left: bool| {
        let h = handle.clone();
        div()
            .id((id, at_left as usize))
            .absolute()
            .top_0()
            .bottom_0()
            .when(at_left, |d| d.left_0())
            .when(!at_left, |d| d.right_0())
            .w(px(SCROLL_EDGE_W))
            .flex()
            .items_center()
            .when(at_left, |d| d.justify_start())
            .when(!at_left, |d| d.justify_end())
            .bg(linear_gradient(
                angle,
                linear_color_stop(bg, 0.35),
                linear_color_stop(bg.opacity(0.), 1.),
            ))
            .cursor_pointer()
            .block_mouse_except_scroll()
            .on_click(move |_, window, _| {
                let view = f32::from(h.bounds().size.width);
                let max = f32::from(h.max_offset().x);
                let step = (view - 2. * SCROLL_EDGE_W).max(view * 0.5);
                let x = -f32::from(h.offset().x) + if at_left { -step } else { step };
                h.set_offset(point(px(-x.clamp(0., max)), h.offset().y));
                window.refresh();
            })
            .child(
                div()
                    .size(px(26.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(theme::RADIUS_SM))
                    .bg(theme::overlay())
                    .border_1()
                    .border_color(theme::border_strong())
                    .text_color(theme::text())
                    .child(
                        icons::icon(
                            if at_left {
                                icons::CHEVRON_LEFT
                            } else {
                                icons::CHEVRON_RIGHT
                            },
                            14.,
                        )
                        .text_color(theme::text()),
                    ),
            )
    };
    div()
        .relative()
        .flex()
        .flex_col()
        .min_w_0()
        .child(strip.overflow_x_scroll().track_scroll(handle))
        .child(
            // The strip updates its scroll bounds during prepaint, after render read them.
            canvas(
                move |_, window, _| {
                    if edges(&check) != shown {
                        window.request_animation_frame();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_0(),
        )
        .when(left, |d| d.child(edge(90., true)))
        .when(right, |d| d.child(edge(270., false)))
}
