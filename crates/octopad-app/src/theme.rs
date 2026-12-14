//! The app palette.
//!
//! GPUI Kit owns the colours: its theme follows the Windows light/dark
//! appearance and every kit component (buttons, tabs, sidebar, dialogs) draws
//! from it. The pad only needs a handful of semantic roles for its own cards
//! and key tiles, so they are read from that same theme instead of a second,
//! hand-picked set; the app and the kit can then never disagree.
use gpui_kit::component::Theme;
use gpui_kit::{Hsla, Rgba, rgb};

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub bg: u32,
    pub panel: u32,
    pub card: u32,
    pub card_active: u32,
    pub border: u32,
    pub text: u32,
    pub muted: u32,
    pub accent: u32,
    pub accent_fg: u32,
    pub ok: u32,
    pub warn: u32,
    pub err: u32,
    /// Single / double / hold, like the Linux app's trigger colours.
    pub trigger_single: u32,
    pub trigger_double: u32,
    pub trigger_hold: u32,
}

impl Palette {
    /// A packed `0xRRGGBB` value as a colour GPUI accepts.
    pub fn color(&self, value: u32) -> Rgba {
        rgb(value)
    }
    pub fn bg(&self) -> Rgba {
        rgb(self.bg)
    }
    pub fn panel(&self) -> Rgba {
        rgb(self.panel)
    }
    pub fn card(&self) -> Rgba {
        rgb(self.card)
    }
    pub fn border(&self) -> Rgba {
        rgb(self.border)
    }
    pub fn text(&self) -> Rgba {
        rgb(self.text)
    }
    pub fn muted(&self) -> Rgba {
        rgb(self.muted)
    }
    pub fn accent(&self) -> Rgba {
        rgb(self.accent)
    }
}

/// `Hsla` to the packed form the palette stores (alpha is dropped).
fn pack(colour: Hsla) -> u32 {
    let rgba = colour.to_rgb();
    let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u32;
    (channel(rgba.r) << 16) | (channel(rgba.g) << 8) | channel(rgba.b)
}

pub fn palette(theme: &Theme) -> Palette {
    Palette {
        bg: pack(theme.background),
        panel: pack(theme.sidebar),
        card: pack(theme.secondary),
        card_active: pack(theme.accent),
        border: pack(theme.border),
        text: pack(theme.foreground),
        muted: pack(theme.muted_foreground),
        accent: pack(theme.primary),
        accent_fg: pack(theme.primary_foreground),
        ok: pack(theme.success),
        warn: pack(theme.warning),
        err: pack(theme.danger),
        trigger_single: pack(theme.primary),
        trigger_double: pack(theme.success),
        trigger_hold: pack(theme.warning),
    }
}
