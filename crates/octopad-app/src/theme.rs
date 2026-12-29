//! The app palette.
//!
//! GPUI Kit owns the colours: its theme follows the Windows light/dark
//! appearance and every kit component (buttons, tabs, sidebar, dialogs) draws
//! from it. The pad only needs a handful of semantic roles for its own cards
//! and key tiles, so they are read from that same theme instead of a second,
//! hand-picked set; the app and the kit can then never disagree.
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, BoxShadow, Hsla, Pixels, Rgba, hsla, point, px, rgb};
use octopad_core::ThemePref;

/// Rounded window corner radius for client-decorated windows (Linux).
/// Matches `theme.radius_lg` and the Soft Neo palette.
pub const WINDOW_RADIUS: Pixels = px(16.);

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    /// Dark surfaces; the neumorphic shadows flip with it.
    pub dark: bool,
    pub bg: u32,
    pub panel: u32,
    pub card: u32,
    pub border: u32,
    pub text: u32,
    pub muted: u32,
    pub accent: u32,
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

    /// Modern soft elevation shadow: subtle cast downward with a whisper of
    /// top highlight so surfaces separate cleanly in both light and dark modes.
    pub fn raised(&self, size: f32) -> Vec<BoxShadow> {
        if self.dark {
            vec![
                BoxShadow {
                    color: hsla(0., 0., 0., 0.50),
                    offset: point(px(0.), px(size * 0.6)),
                    blur_radius: px(size * 2.0),
                    spread_radius: px(0.),
                    inset: false,
                },
                BoxShadow {
                    color: hsla(0., 0., 1., 0.04),
                    offset: point(px(0.), px(-1.)),
                    blur_radius: px(0.),
                    spread_radius: px(0.),
                    inset: false,
                },
            ]
        } else {
            vec![
                BoxShadow {
                    color: hsla(0.62, 0.22, 0.30, 0.08),
                    offset: point(px(0.), px(size * 0.5)),
                    blur_radius: px(size * 2.0),
                    spread_radius: px(0.),
                    inset: false,
                },
                BoxShadow {
                    color: hsla(0.62, 0.16, 0.45, 0.05),
                    offset: point(px(0.), px(1.)),
                    blur_radius: px(2.),
                    spread_radius: px(0.),
                    inset: false,
                },
            ]
        }
    }
}

fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

fn shade(colour: Hsla, by: f32) -> Hsla {
    Hsla {
        l: (colour.l + by).clamp(0., 1.),
        ..colour
    }
}

/// Apply the saved choice: pick light or dark (the system's when asked to),
/// load the kit theme for it and paint the Soft Neo palette over the top.
pub fn apply(pref: ThemePref, cx: &mut App) {
    let dark = match pref {
        ThemePref::Dark => true,
        ThemePref::Light => false,
        ThemePref::System => ThemeMode::from(cx.window_appearance()).is_dark(),
    };
    Theme::change(
        if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
    Theme::update(cx, |theme| paint(theme, dark));
}

/// One scheme's base colours.
struct Scheme {
    bg: u32,
    surface: u32,
    sunken: u32,
    border: u32,
    text: u32,
    muted: u32,
    accent: u32,
    accent_fg: u32,
    ok: u32,
    warn: u32,
    err: u32,
    info: u32,
}

const DARK: Scheme = Scheme {
    bg: 0x13151a,
    surface: 0x1b1e26,
    sunken: 0x0e1015,
    border: 0x2a2f3c,
    text: 0xf0f2f7,
    muted: 0x8c95a8,
    accent: 0x8b7bff,
    accent_fg: 0x120d2e,
    ok: 0x4ade80,
    warn: 0xfbbf24,
    err: 0xf87171,
    info: 0x60a5fa,
};

const LIGHT: Scheme = Scheme {
    bg: 0xf3f5f9,
    surface: 0xffffff,
    sunken: 0xe6eaf2,
    border: 0xdce1eb,
    text: 0x161922,
    muted: 0x5e677a,
    accent: 0x6355e8,
    accent_fg: 0xffffff,
    ok: 0x15803d,
    warn: 0xb45309,
    err: 0xdc2626,
    info: 0x2563eb,
};

fn paint(theme: &mut Theme, dark: bool) {
    let s = if dark { &DARK } else { &LIGHT };
    let lift = if dark { 0.09 } else { -0.07 };
    let (bg, surface, sunken, border) = (hex(s.bg), hex(s.surface), hex(s.sunken), hex(s.border));
    let (text, muted, accent, accent_fg) =
        (hex(s.text), hex(s.muted), hex(s.accent), hex(s.accent_fg));

    theme.radius = px(12.);
    theme.radius_lg = px(16.);
    theme.window_radius = WINDOW_RADIUS;

    theme.background = bg;
    theme.foreground = text;
    theme.muted = sunken;
    theme.muted_foreground = muted;
    theme.border = border;
    theme.window_border = border;
    // Outlines must read as controls, so they are stronger than card edges.
    theme.input = if dark { hex(0x434a5a) } else { hex(0xaab1bf) };
    theme.ring = accent;
    theme.caret = accent;
    theme.link = accent;
    theme.link_hover = shade(accent, 0.06);
    theme.link_active = shade(accent, -0.06);
    theme.selection = Hsla { a: 0.3, ..accent };

    theme.popover = surface;
    theme.popover_foreground = text;

    theme.primary = accent;
    theme.primary_hover = shade(accent, 0.06);
    theme.primary_active = shade(accent, -0.06);
    theme.primary_foreground = accent_fg;
    // Buttons have their own colours in the kit; they do not follow `primary`.
    theme.button_primary = theme.primary;
    theme.button_primary_hover = theme.primary_hover;
    theme.button_primary_active = theme.primary_active;
    theme.button_primary_foreground = accent_fg;

    theme.accent = shade(surface, lift);
    theme.accent_foreground = text;
    theme.secondary = surface;
    theme.secondary_hover = shade(surface, lift);
    theme.secondary_active = shade(surface, lift * 1.6);
    theme.secondary_foreground = text;

    theme.success = hex(s.ok);
    theme.warning = hex(s.warn);
    theme.danger = hex(s.err);
    theme.info = hex(s.info);

    theme.sidebar = bg;
    theme.sidebar_foreground = text;
    theme.sidebar_border = border;
    theme.sidebar_accent = surface;
    theme.sidebar_accent_foreground = text;
    theme.sidebar_primary = accent;
    theme.sidebar_primary_foreground = accent_fg;

    theme.title_bar = bg;
    theme.title_bar_border = border;

    theme.tab_bar = sunken;
    theme.tab_bar_segmented = sunken;
    theme.tab = sunken;
    theme.tab_active = surface;
    theme.tab_active_foreground = text;
    theme.tab_foreground = muted;
}

/// `Hsla` to the packed form the palette stores (alpha is dropped).
fn pack(colour: Hsla) -> u32 {
    let rgba = colour.to_rgb();
    let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u32;
    (channel(rgba.r) << 16) | (channel(rgba.g) << 8) | channel(rgba.b)
}

pub fn palette(theme: &Theme) -> Palette {
    Palette {
        dark: theme.is_dark(),
        bg: pack(theme.background),
        panel: pack(theme.sidebar),
        card: pack(theme.secondary),
        border: pack(theme.border),
        text: pack(theme.foreground),
        muted: pack(theme.muted_foreground),
        accent: pack(theme.primary),
        ok: pack(theme.success),
        warn: pack(theme.warning),
        err: pack(theme.danger),
        trigger_single: pack(theme.primary),
        trigger_double: pack(theme.success),
        trigger_hold: pack(theme.warning),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn primary_buttons_use_the_accent_colour() {
        for (dark, scheme) in [(true, &DARK), (false, &LIGHT)] {
            let mut theme = Theme::default();
            paint(&mut theme, dark);
            assert_eq!(theme.button_primary, hex(scheme.accent));
            assert_eq!(theme.button_primary_foreground, hex(scheme.accent_fg));
        }
    }

    #[::core::prelude::v1::test]
    fn window_corners_and_border_follow_the_theme() {
        for (dark, scheme) in [(true, &DARK), (false, &LIGHT)] {
            let mut theme = Theme::default();
            paint(&mut theme, dark);
            assert_eq!(theme.window_radius, WINDOW_RADIUS);
            assert_eq!(theme.window_border, hex(scheme.border));
        }
    }
}
