//! Paddock Editorial dark palette for cm-rs.
//!
//! Three-tier semantic tokens: deep obsidian canvas, layered graphite surfaces,
//! subtle alpha hairlines (no harsh border soup), and crimson reserved for
//! primary CTAs, active nav underline, slider fills, and focus rings.

use gpui::{Rgba, rgb, rgba};

// Radius / spacing / chrome constants
pub const RADIUS_SM: f32 = 7.0;
pub const RADIUS_MD: f32 = 11.0;
pub const MIN_TARGET_H: f32 = 36.0;
pub const TOP_BAR_H: f32 = 52.0;
pub const FOOTER_H: f32 = 48.0;
/// Shared max content width for centered pages (Settings, Mods, Replays, Presets) so
/// switching sub-tabs never shifts horizontal margins.
pub const CONTENT_MAX_W: f32 = 1120.0;

// Base canvas and layered surfaces
pub fn bg() -> Rgba {
    rgb(0x0b0c0f)
}
pub fn surface() -> Rgba {
    rgb(0x12141a)
}
pub fn raised() -> Rgba {
    rgb(0x181b22)
}
pub fn overlay() -> Rgba {
    rgb(0x20242e)
}
pub fn input_bg() -> Rgba {
    rgb(0x090a0d)
}

// Neutral elevated pill for active segmented options / secondary toggles
pub fn active_pill() -> Rgba {
    rgb(0x272c38)
}
pub fn active_pill_border() -> Rgba {
    rgba(0xffffff24)
}

// Subtle translucent hairlines and dividers (replaces heavy #2c2f35 borders)
pub fn border() -> Rgba {
    rgba(0xffffff12)
}
pub fn border_strong() -> Rgba {
    rgba(0xffffff22)
}
pub fn divider() -> Rgba {
    rgba(0xffffff0e)
}

// Studio backdrop gradients for car/track showcases (deep obsidian so AC's black studio car renders blend seamlessly)
pub fn stage_top() -> Rgba {
    rgb(0x090b0f)
}
pub fn stage_bottom() -> Rgba {
    rgb(0x040507)
}

// Text & foreground tokens
pub fn text() -> Rgba {
    rgb(0xf1f2f5)
}
pub fn muted() -> Rgba {
    rgb(0x8f95a3)
}
pub fn faint() -> Rgba {
    rgb(0x5b606e)
}

// Accent tokens (reserved for primary CTAs, nav underline, slider fill, focus)
pub fn accent() -> Rgba {
    rgb(0xf73152)
}
pub fn accent_hover() -> Rgba {
    rgb(0xff4d6b)
}
pub fn accent_soft() -> Rgba {
    rgba(0xf7315224)
}
pub fn accent_border() -> Rgba {
    rgba(0xf731525c)
}
pub fn accent_text() -> Rgba {
    rgb(0xff7a92)
}
pub fn on_accent() -> Rgba {
    rgb(0x111111)
}

// Focus & CTA glow tokens
pub fn focus_glow() -> Rgba {
    rgba(0xf731524d)
}
pub fn cta_shadow() -> Rgba {
    rgba(0xf7315240)
}

// Semantic status tokens
pub fn ok() -> Rgba {
    rgb(0x5fc77a)
}
pub fn ok_soft() -> Rgba {
    rgba(0x5fc77a24)
}
pub fn ok_border() -> Rgba {
    rgba(0x5fc77a57)
}
pub fn error() -> Rgba {
    // Amber, deliberately NOT red so errors never look like the accent
    rgb(0xffa23d)
}
pub fn error_soft() -> Rgba {
    rgba(0xffa23d21)
}
pub fn error_border() -> Rgba {
    rgba(0xffa23d59)
}

// Medal tones (Career / Special Events)
pub fn medal_bronze() -> Rgba {
    rgb(0xcd9360)
}
pub fn medal_silver() -> Rgba {
    rgb(0xc6cbd4)
}
pub fn medal_gold() -> Rgba {
    rgb(0xe7bc53)
}

// Translucent overlays and drop shadows
pub fn scrim() -> Rgba {
    rgba(0x090a0dcc)
}
pub fn shadow() -> Rgba {
    rgba(0x00000080)
}
