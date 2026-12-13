//! The app palette.
//!
//! GPUI Kit ships light and dark themes; the pad only needs a handful of
//! semantic roles, so they are named once here instead of being spelled out in
//! every page. Values follow the Windows light/dark appearance that
//! [`crate::app::OctoPadApp`] reads from the window at startup.

use gpui_kit::component::ThemeMode;
use gpui_kit::{Rgba, rgb};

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

const LIGHT: Palette = Palette {
    bg: 0xf6f5f4,          // window background
    panel: 0xffffff,       // sidebar / inspector
    card: 0xffffff,        // key cards
    card_active: 0xeaeefb, // selected key card
    border: 0xd6d2cd,
    text: 0x1d1d20,
    muted: 0x6f6a66,
    accent: 0x2a63d4,
    accent_fg: 0xffffff,
    ok: 0x1f8a4c,
    warn: 0xb57600,
    err: 0xc02a2a,
    trigger_single: 0x2a63d4,
    trigger_double: 0x1f8a4c,
    trigger_hold: 0xc4740a,
};

const DARK: Palette = Palette {
    bg: 0x1e1e20,
    panel: 0x26262a,
    card: 0x2d2d32,
    card_active: 0x323a52,
    border: 0x3a3a41,
    text: 0xf2f1ef,
    muted: 0xa7a3a0,
    accent: 0x7aa2f7,
    accent_fg: 0x14161c,
    ok: 0x53c07a,
    warn: 0xe0a13a,
    err: 0xf06a6a,
    trigger_single: 0x7aa2f7,
    trigger_double: 0x53c07a,
    trigger_hold: 0xe0a13a,
};

pub fn palette(mode: ThemeMode) -> Palette {
    match mode {
        ThemeMode::Light => LIGHT,
        ThemeMode::Dark => DARK,
    }
}
