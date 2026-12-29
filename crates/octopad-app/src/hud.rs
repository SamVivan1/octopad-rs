//! On-screen HUD: minimalist icon-led OSD pill and quick 2x4 cheat-sheet overlay
//! with fluid enter/update/exit motion.
//!
//! Platform behavior:
//! - Linux Wayland (wlroots/KDE/etc.): `WindowKind::LayerShell` on the Overlay layer.
//! - Linux Wayland without `zwlr_layer_shell_v1` (GNOME/Mutter): transparent GTK3
//!   XWayland `WindowType::Popup` windows (`hud_gtk.rs`) with crisp Cairo vector
//!   icons and 60 fps enter/update/exit animations at the exact user-chosen corner,
//!   falling back to `notify-send` (`-u normal`) only when XWayland is unavailable.
//! - Linux X11: `WindowKind::PopUp` (override-redirect notification window).
//! - Windows: `WindowKind::PopUp` + Win32 `WS_EX_TOPMOST | WS_EX_NOACTIVATE |
//!   WS_EX_TOOLWINDOW` (and `WS_EX_TRANSPARENT` for click-through OSD).

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::*;
use octopad_core::{Action, Button, HudKind, HudPosition, HudSettings, ModeId, Snapshot, Trigger};

pub(crate) const OSD_SIZE: Size<Pixels> = Size {
    width: px(236.),
    height: px(44.),
};
pub(crate) const CHEAT_SHEET_SIZE: Size<Pixels> = Size {
    width: px(464.),
    height: px(196.),
};
pub(crate) const HUD_MARGIN: Pixels = px(16.);
pub(crate) const ENTER_MS: u64 = 200;
pub(crate) const EXIT_MS: u64 = 150;
pub(crate) const PULSE_MS: u64 = 140;
pub(crate) const SLIDE_HEADROOM: f32 = 14.;

/// Semantic icon shared by the GPUI overlays and the Cairo GTK3 renderer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HudIcon {
    OctoPad,
    Layers,
    SwitchHost,
    Alert,
    Mic,
    MicOff,
    VolumeUp,
    VolumeDown,
    VolumeMute,
    Play,
    SkipNext,
    SkipPrev,
    Music,
    Monitor,
    Sun,
    House,
    Webhook,
    Send,
    Globe,
    Terminal,
    Screenshot,
    Lock,
    Keyboard,
    Type,
    ClipboardPaste,
    AppWindow,
    Timer,
    Zap,
}

impl HudIcon {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 28] = [
        Self::OctoPad,
        Self::Layers,
        Self::SwitchHost,
        Self::Alert,
        Self::Mic,
        Self::MicOff,
        Self::VolumeUp,
        Self::VolumeDown,
        Self::VolumeMute,
        Self::Play,
        Self::SkipNext,
        Self::SkipPrev,
        Self::Music,
        Self::Monitor,
        Self::Sun,
        Self::House,
        Self::Webhook,
        Self::Send,
        Self::Globe,
        Self::Terminal,
        Self::Screenshot,
        Self::Lock,
        Self::Keyboard,
        Self::Type,
        Self::ClipboardPaste,
        Self::AppWindow,
        Self::Timer,
        Self::Zap,
    ];

    /// Corresponding bundled Lucide icon for GPUI (`None` for the OctoPad logo mark).
    pub(crate) fn icon_name(self) -> Option<IconName> {
        Some(match self {
            Self::OctoPad => return None,
            Self::Layers => IconName::Layers,
            Self::SwitchHost => IconName::MonitorSmartphone,
            Self::Alert => IconName::CircleAlert,
            Self::Mic => IconName::Mic,
            Self::MicOff => IconName::MicOff,
            Self::VolumeUp => IconName::Volume2,
            Self::VolumeDown => IconName::Volume1,
            Self::VolumeMute => IconName::VolumeX,
            Self::Play => IconName::Play,
            Self::SkipNext => IconName::SkipForward,
            Self::SkipPrev => IconName::SkipBack,
            Self::Music => IconName::Music,
            Self::Monitor => IconName::Monitor,
            Self::Sun => IconName::SunMedium,
            Self::House => IconName::House,
            Self::Webhook => IconName::Webhook,
            Self::Send => IconName::Send,
            Self::Globe => IconName::Globe,
            Self::Terminal => IconName::SquareTerminal,
            Self::Screenshot => IconName::Camera,
            Self::Lock => IconName::Lock,
            Self::Keyboard => IconName::Keyboard,
            Self::Type => IconName::Type,
            Self::ClipboardPaste => IconName::ClipboardPaste,
            Self::AppWindow => IconName::AppWindow,
            Self::Timer => IconName::Timer,
            Self::Zap => IconName::Zap,
        })
    }
}

/// Map an action kind / system preset / media key hint to a crisp semantic icon.
fn icon_for_hint(hint: &str, detail_lower: &str) -> HudIcon {
    match hint {
        "mic_toggle_mute" => {
            if detail_lower.contains("unmuted") {
                HudIcon::Mic
            } else {
                HudIcon::MicOff
            }
        }
        "volume_toggle_mute" | "media:MUTE" => {
            if detail_lower.contains("unmuted") {
                HudIcon::VolumeUp
            } else {
                HudIcon::VolumeMute
            }
        }
        "volume_up_5" | "media:VOL_UP" => HudIcon::VolumeUp,
        "volume_down_5" | "media:VOL_DOWN" => HudIcon::VolumeDown,
        "media_play_pause" | "media:PLAY_PAUSE" => HudIcon::Play,
        "media_next" | "media:NEXT_TRACK" => HudIcon::SkipNext,
        "media_prev" | "media:PREV_TRACK" => HudIcon::SkipPrev,
        "open_terminal" | "bash_script" => HudIcon::Terminal,
        "screenshot_interactive" => HudIcon::Screenshot,
        "lock_screen" => HudIcon::Lock,
        "monitor_input" => HudIcon::Monitor,
        "monitor_brightness" => HudIcon::Sun,
        "audio_output" => HudIcon::VolumeUp,
        "home_assistant" => HudIcon::House,
        "ha_webhook" => HudIcon::Webhook,
        "http_request" => HudIcon::Send,
        "open_url" => HudIcon::Globe,
        "launch_app" => HudIcon::AppWindow,
        "shortcut" => HudIcon::Keyboard,
        "text" => HudIcon::Type,
        "clipboard_paste" => HudIcon::ClipboardPaste,
        "media" => HudIcon::Music,
        "delay" => HudIcon::Timer,
        "mode_toggle" => HudIcon::Layers,
        "host_switch" => HudIcon::SwitchHost,
        _ => HudIcon::Zap,
    }
}

pub(crate) fn resolve_osd_icon(kind: HudKind, action: Option<&str>, detail: &str) -> HudIcon {
    match kind {
        HudKind::Error => HudIcon::Alert,
        HudKind::Layer => HudIcon::Layers,
        HudKind::Host => HudIcon::SwitchHost,
        HudKind::Preset => HudIcon::OctoPad,
        HudKind::Action => match action {
            Some(hint) => icon_for_hint(hint, &detail.to_ascii_lowercase()),
            None => HudIcon::OctoPad,
        },
    }
}

fn hint_for_action(action: &Action) -> String {
    match action.kind.as_str() {
        "system_action" => action.str_field("presetId").to_string(),
        "media" => format!("media:{}", action.str_field("mediaKey")),
        other => other.to_string(),
    }
}

pub(crate) fn resolve_button_icon(button: &Button, index: usize) -> Option<HudIcon> {
    if index == octopad_core::config::RESERVED_BUTTON {
        return Some(HudIcon::Layers);
    }
    for trigger in Trigger::ALL {
        if let Some(action) = button.actions(trigger).into_iter().find(|a| !a.is_none()) {
            return Some(icon_for_hint(&hint_for_action(&action), ""));
        }
    }
    None
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CheatTile {
    pub icon: Option<HudIcon>,
    pub label: String,
    pub secondary: Option<String>,
    pub empty: bool,
}

fn short_action_label(action: &Action) -> String {
    if action.is("text") {
        "Text".to_string()
    } else if action.is("clipboard_paste") {
        "Paste".to_string()
    } else if action.is("system_action") {
        match action.str_field("presetId") {
            "mic_toggle_mute" => "Mic mute".into(),
            "volume_up_5" => "Vol +".into(),
            "volume_down_5" => "Vol -".into(),
            "volume_toggle_mute" => "Mute".into(),
            "lock_screen" => "Lock".into(),
            "open_terminal" => "Terminal".into(),
            "screenshot_interactive" => "Shot".into(),
            "media_play_pause" => "Play".into(),
            "media_next" => "Next".into(),
            "media_prev" => "Prev".into(),
            _ => action.summary(),
        }
    } else {
        action.summary()
    }
}

/// Minimal keycap tile content for the 2x4 cheat sheet.
/// Raw `text` payloads are never shown (they may hold secrets typed by `padtype`).
pub(crate) fn cheat_sheet_tile(button: &Button, index: usize) -> CheatTile {
    if index == octopad_core::config::RESERVED_BUTTON {
        return CheatTile {
            icon: Some(HudIcon::Layers),
            label: "Pad control".into(),
            secondary: Some("2× Host  ━ Switch".into()),
            empty: false,
        };
    }

    let first_of = |trigger: Trigger| button.actions(trigger).into_iter().find(|a| !a.is_none());
    let single = first_of(Trigger::Single);
    let double = first_of(Trigger::Double);
    let hold = first_of(Trigger::Hold);

    if single.is_none() && double.is_none() && hold.is_none() {
        return CheatTile {
            icon: None,
            label: String::new(),
            secondary: None,
            empty: true,
        };
    }

    let icon = resolve_button_icon(button, index);
    let label = if !button.label.trim().is_empty() {
        button.label.trim().to_string()
    } else if let Some(action) = single.as_ref().or(double.as_ref()).or(hold.as_ref()) {
        short_action_label(action)
    } else {
        format!("Key {}", index + 1)
    };

    let mut sec = Vec::new();
    if let Some(action) = double.as_ref() {
        sec.push(format!("2× {}", short_action_label(action)));
    }
    if let Some(action) = hold.as_ref() {
        sec.push(format!("━ {}", short_action_label(action)));
    }
    let secondary = if sec.is_empty() {
        None
    } else {
        Some(sec.join("  "))
    };

    CheatTile {
        icon,
        label,
        secondary,
        empty: false,
    }
}

/// Quartic ease-out for crisp, settling entrances.
pub(crate) fn ease_out_quart(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(4)
}

/// Cubic ease-in for gentle, swift exits.
pub(crate) fn ease_in_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t.powi(3)
}

/// Slide sign: `+1` slides up from bottom edges, `-1` slides down from top edges.
pub(crate) fn slide_direction(position: HudPosition) -> i32 {
    match position {
        HudPosition::TopLeft | HudPosition::TopCenter | HudPosition::TopRight => -1,
        HudPosition::BottomLeft | HudPosition::BottomCenter | HudPosition::BottomRight => 1,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OsdPayload {
    pub kind: HudKind,
    pub icon: HudIcon,
    pub detail: String,
    /// Optional quiet key hint (e.g. `B4`, `B4 2×`, `B4 ━`) shown only for key events.
    pub key_hint: Option<String>,
    /// Consecutive identical rapid events while the pill is still visible.
    pub repeat: u32,
}

impl OsdPayload {
    pub(crate) fn same_event(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.icon == other.icon
            && self.detail == other.detail
            && self.key_hint == other.key_hint
    }
}

/// Merge a rapid incoming OSD event into the currently visible/pending pill:
/// identical consecutive events increment `repeat`, while different ones
/// replace immediately with `repeat = 1`.
pub(crate) fn merge_rapid_osd(
    current: Option<&OsdPayload>,
    mut incoming: OsdPayload,
) -> OsdPayload {
    incoming.repeat = match current {
        Some(prev) if prev.same_event(&incoming) => prev.repeat.max(1).saturating_add(1),
        _ => 1,
    };
    incoming
}

/// Format the quiet right-hand hint combining optional key label and repeat count.
pub(crate) fn format_osd_right_hint(key_hint: Option<&str>, repeat: u32) -> Option<String> {
    match (key_hint, repeat) {
        (Some(hint), r) if r > 1 => Some(format!("{hint} ×{r}")),
        (Some(hint), _) => Some(hint.to_string()),
        (None, r) if r > 1 => Some(format!("×{r}")),
        (None, _) => None,
    }
}

/// Compute window origin inside `screen` for `position`, clamped so the overlay
/// stays inside the display bounds.
pub(crate) fn compute_bounds(
    screen: Bounds<Pixels>,
    overlay: Size<Pixels>,
    position: HudPosition,
    margin: Pixels,
) -> Bounds<Pixels> {
    let min_x = screen.origin.x;
    let max_x = (screen.origin.x + screen.size.width - overlay.width).max(min_x);
    let min_y = screen.origin.y;
    let max_y = (screen.origin.y + screen.size.height - overlay.height).max(min_y);

    let x = match position {
        HudPosition::TopLeft | HudPosition::BottomLeft => screen.origin.x + margin,
        HudPosition::TopCenter | HudPosition::BottomCenter => {
            screen.origin.x + (screen.size.width - overlay.width) / 2.
        }
        HudPosition::TopRight | HudPosition::BottomRight => {
            screen.origin.x + screen.size.width - overlay.width - margin
        }
    }
    .clamp(min_x, max_x);

    let y = match position {
        HudPosition::TopLeft | HudPosition::TopCenter | HudPosition::TopRight => {
            screen.origin.y + margin
        }
        HudPosition::BottomLeft | HudPosition::BottomCenter | HudPosition::BottomRight => {
            screen.origin.y + screen.size.height - overlay.height - margin
        }
    }
    .clamp(min_y, max_y);

    Bounds {
        origin: point(x, y),
        size: overlay,
    }
}

#[cfg(target_os = "linux")]
fn layer_anchor(position: HudPosition) -> gpui_kit::layer_shell::Anchor {
    use gpui_kit::layer_shell::Anchor;
    match position {
        HudPosition::TopLeft => Anchor::TOP | Anchor::LEFT,
        HudPosition::TopCenter => Anchor::TOP,
        HudPosition::TopRight => Anchor::TOP | Anchor::RIGHT,
        HudPosition::BottomLeft => Anchor::BOTTOM | Anchor::LEFT,
        HudPosition::BottomCenter => Anchor::BOTTOM,
        HudPosition::BottomRight => Anchor::BOTTOM | Anchor::RIGHT,
    }
}

struct HudColors {
    shell: Hsla,
    well: Hsla,
    well_empty: Hsla,
    hairline: Hsla,
    ink: Hsla,
    muted: Hsla,
    accent: Hsla,
    err: Hsla,
}

fn hud_colors(dark: bool) -> HudColors {
    if dark {
        HudColors {
            shell: Hsla {
                a: 0.95,
                ..rgb(0x121317).into()
            },
            well: rgb(0x1b1d24).into(),
            well_empty: Hsla {
                a: 0.42,
                ..rgb(0x1b1d24).into()
            },
            hairline: hsla(0., 0., 1., 0.08),
            ink: rgb(0xf1f2f6).into(),
            muted: rgb(0x858b99).into(),
            accent: rgb(0x8b7bff).into(),
            err: rgb(0xf87171).into(),
        }
    } else {
        HudColors {
            shell: Hsla {
                a: 0.96,
                ..rgb(0xf5f6f8).into()
            },
            well: rgb(0xffffff).into(),
            well_empty: Hsla {
                a: 0.45,
                ..rgb(0xffffff).into()
            },
            hairline: hsla(0.6, 0.28, 0.14, 0.09),
            ink: rgb(0x14161c).into(),
            muted: rgb(0x687082).into(),
            accent: rgb(0x6c5ce7).into(),
            err: rgb(0xdc2626).into(),
        }
    }
}

fn hud_logo() -> Arc<Image> {
    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        include_bytes!("../assets/octopad-128.png").to_vec(),
    ))
}

fn render_hud_icon(icon: HudIcon, px_size: f32, color: Hsla, logo: &Arc<Image>) -> AnyElement {
    match icon.icon_name() {
        Some(name) => Icon::new(name)
            .size(px(px_size))
            .text_color(color)
            .into_any_element(),
        None => img(logo.clone())
            .size(px(px_size))
            .flex_none()
            .into_any_element(),
    }
}

#[cfg(target_os = "linux")]
fn is_wayland_session() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
}

#[cfg(target_os = "linux")]
fn send_desktop_osd(payload: &OsdPayload, duration_ms: u32) {
    let title = payload.key_hint.clone().unwrap_or_else(|| "OctoPad".into());
    let detail = payload.detail.clone();
    // GNOME Shell suppresses `-u low` banners, so use `normal` as the last resort.
    let timeout = duration_ms.to_string();
    let _ = std::thread::Builder::new()
        .name("octopad-osd-notify".into())
        .spawn(move || {
            let _ = std::process::Command::new("notify-send")
                .args([
                    "-a",
                    "OctoPad",
                    "-u",
                    "normal",
                    "-e",
                    "-t",
                    &timeout,
                    "-h",
                    "string:x-canonical-private-synchronous:octopad-osd",
                    "--",
                    &title,
                    &detail,
                ])
                .status();
        });
}

// ----------------------------------------------------------------- OSD view

pub(crate) struct OsdView {
    pub data: OsdPayload,
    pub position: HudPosition,
    pub exiting: bool,
    pub pulse: bool,
    pub anim_id: u64,
    logo: Arc<Image>,
}

impl Render for OsdView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = hud_colors(cx.theme().is_dark());
        let icon_color = if self.data.kind == HudKind::Error {
            c.err
        } else {
            c.ink
        };
        let slide_sign = slide_direction(self.position) as f32;
        let slide = slide_sign * 12.;
        let exiting = self.exiting;
        let pulse = self.pulse;
        let right_hint = format_osd_right_hint(self.data.key_hint.as_deref(), self.data.repeat);
        let card = h_flex()
            .w(OSD_SIZE.width)
            .h(OSD_SIZE.height)
            .items_center()
            .gap_2p5()
            .px_3()
            .rounded(px(13.))
            .bg(c.shell)
            .border_1()
            .border_color(c.hairline)
            .overflow_hidden()
            .child(render_hud_icon(self.data.icon, 18., icon_color, &self.logo))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(c.ink)
                    .truncate()
                    .child(self.data.detail.clone()),
            )
            .child(if let Some(hint) = right_hint {
                div()
                    .flex_none()
                    .text_size(px(10.5))
                    .text_color(c.muted)
                    .child(hint)
                    .into_any_element()
            } else {
                div().into_any_element()
            });

        let animated = if exiting {
            card.with_animation(
                ("osd-exit", self.anim_id),
                Animation::new(Duration::from_millis(EXIT_MS)),
                move |el, t| {
                    let e = ease_in_cubic(t);
                    el.opacity(1.0 - e).relative().top(px(slide * 0.65 * e))
                },
            )
            .into_any_element()
        } else if pulse {
            card.with_animation(
                ("osd-pulse", self.anim_id),
                Animation::new(Duration::from_millis(PULSE_MS)),
                move |el, t| {
                    let nudge = -slide_sign * 3.0 * (std::f32::consts::PI * t).sin();
                    el.opacity(1.0).relative().top(px(nudge))
                },
            )
            .into_any_element()
        } else {
            card.with_animation(
                ("osd-enter", self.anim_id),
                Animation::new(Duration::from_millis(ENTER_MS)),
                move |el, t| {
                    let e = ease_out_quart(t);
                    el.opacity(e).relative().top(px(slide * (1.0 - e)))
                },
            )
            .into_any_element()
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_end()
            .child(animated)
    }
}

// --------------------------------------------------------- Cheat-sheet view

type CloseFn = Rc<dyn Fn(&mut Window, &mut App)>;

pub(crate) struct CheatSheetView {
    pub snapshot: Arc<Snapshot>,
    pub mode_index: u8,
    pub pinned: bool,
    pub position: HudPosition,
    pub exiting: bool,
    pub anim_id: u64,
    focus: FocusHandle,
    logo: Arc<Image>,
    on_close: CloseFn,
}

impl CheatSheetView {
    fn new(
        snapshot: Arc<Snapshot>,
        mode_index: u8,
        pinned: bool,
        position: HudPosition,
        on_close: CloseFn,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            snapshot,
            mode_index,
            pinned,
            position,
            exiting: false,
            anim_id: 1,
            focus: cx.focus_handle(),
            logo: hud_logo(),
            on_close,
        }
    }

    fn key_tile(&self, c: &HudColors, index: usize) -> impl IntoElement {
        let button = self
            .snapshot
            .config
            .button(self.mode_index as usize, index)
            .cloned()
            .unwrap_or_default();
        let tile = cheat_sheet_tile(&button, index);
        let highlighted = self.snapshot.last_press.is_some_and(|press| {
            press.mode.index() == self.mode_index as usize && press.index as usize == index
        });
        let bg = if tile.empty { c.well_empty } else { c.well };
        let border = if highlighted { c.accent } else { c.hairline };

        let top = h_flex()
            .w_full()
            .items_center()
            .child(if let Some(icon) = tile.icon {
                render_hud_icon(icon, 15., c.ink, &self.logo)
            } else {
                div().size(px(15.)).into_any_element()
            })
            .child(div().flex_1())
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(c.muted)
                    .child(format!("{}", index + 1)),
            );

        let mut body = v_flex()
            .flex_1()
            .min_w_0()
            .h(px(72.))
            .p_2()
            .gap_1()
            .rounded(px(10.))
            .bg(bg)
            .border_1()
            .border_color(border)
            .overflow_hidden()
            .child(top);

        if !tile.empty {
            body = body.child(
                div()
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(c.ink)
                    .truncate()
                    .child(tile.label),
            );
            if let Some(secondary) = tile.secondary {
                body = body.child(
                    div()
                        .text_size(px(9.5))
                        .text_color(c.muted)
                        .truncate()
                        .child(secondary),
                );
            }
        }
        body
    }
}

impl Render for CheatSheetView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = hud_colors(cx.theme().is_dark());
        let mode_label = if self.mode_index == 1 {
            "Home Assistant"
        } else {
            "Desktop"
        };
        let host = self.snapshot.device.active_host;
        let on_close = self.on_close.clone();
        let slide = slide_direction(self.position) as f32 * 12.;
        let exiting = self.exiting;

        let panel = v_flex()
            .w(CHEAT_SHEET_SIZE.width)
            .h(CHEAT_SHEET_SIZE.height)
            .p_2p5()
            .gap_2()
            .rounded(px(16.))
            .bg(c.shell)
            .border_1()
            .border_color(c.hairline)
            .child(
                h_flex()
                    .h(px(22.))
                    .items_center()
                    .gap_2()
                    .child(img(self.logo.clone()).size(px(16.)).flex_none())
                    .child(
                        div()
                            .id("cheat-layer-pill")
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.ink)
                            .cursor_pointer()
                            .on_click(cx.listener(|view, _, _, cx| {
                                if view.pinned {
                                    view.mode_index = u8::from(view.mode_index == 0);
                                    cx.notify();
                                }
                            }))
                            .child(mode_label),
                    )
                    .child(div().flex_1())
                    .child(if let Some(host) = host {
                        div()
                            .text_size(px(10.5))
                            .text_color(c.muted)
                            .child(format!("Host {host}"))
                            .into_any_element()
                    } else {
                        div().into_any_element()
                    })
                    .child(if self.pinned {
                        let close = self.on_close.clone();
                        div()
                            .id("cheat-close")
                            .p_0p5()
                            .rounded_md()
                            .cursor_pointer()
                            .on_click(move |_, window, cx| close(window, cx))
                            .child(Icon::new(IconName::X).size(px(14.)).text_color(c.muted))
                            .into_any_element()
                    } else {
                        div().into_any_element()
                    }),
            )
            .child(v_flex().gap_1p5().children((0..2).map(|row| {
                h_flex()
                    .w_full()
                    .gap_1p5()
                    .children((0..4).map(|col| self.key_tile(&c, row * 4 + col).into_any_element()))
            })));

        let animated = if exiting {
            panel
                .with_animation(
                    ("cheat-exit", self.anim_id),
                    Animation::new(Duration::from_millis(EXIT_MS)),
                    move |el, t| {
                        let e = ease_in_cubic(t);
                        el.opacity(1.0 - e).relative().top(px(slide * 0.65 * e))
                    },
                )
                .into_any_element()
        } else {
            panel
                .with_animation(
                    ("cheat-enter", self.anim_id),
                    Animation::new(Duration::from_millis(ENTER_MS)),
                    move |el, t| {
                        let e = ease_out_quart(t);
                        el.opacity(e).relative().top(px(slide * (1.0 - e)))
                    },
                )
                .into_any_element()
        };

        div()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(move |_, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    on_close(window, cx);
                }
            }))
            .flex()
            .flex_col()
            .justify_end()
            .child(animated)
    }
}

// -------------------------------------------------------------- HUD manager

type PendingCheat = (Arc<Snapshot>, Option<ModeId>, bool, HudSettings);

#[derive(Default)]
pub(crate) struct HudManager {
    osd: Option<(AnyWindowHandle, Entity<OsdView>)>,
    osd_gen: u64,
    osd_opening: bool,
    pending_osd: Option<(OsdPayload, HudSettings)>,
    cheat: Option<(AnyWindowHandle, Entity<CheatSheetView>)>,
    cheat_gen: u64,
    cheat_pinned: bool,
    cheat_opening: bool,
    pending_cheat: Option<PendingCheat>,
    #[cfg(target_os = "linux")]
    layer_shell_supported: Option<bool>,
    #[cfg(target_os = "linux")]
    gtk_hud: Option<crate::hud_gtk::GtkHud>,
}

fn overlay_options(
    bounds: Bounds<Pixels>,
    position: HudPosition,
    namespace: &str,
    interactive: bool,
    use_layer_shell: bool,
) -> WindowOptions {
    #[cfg(target_os = "linux")]
    let kind = if use_layer_shell {
        use gpui_kit::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
        let _ = Anchor::empty();
        WindowKind::LayerShell(LayerShellOptions {
            namespace: namespace.to_string(),
            layer: Layer::Overlay,
            anchor: layer_anchor(position),
            exclusive_zone: None,
            exclusive_edge: None,
            margin: Some((HUD_MARGIN, HUD_MARGIN, HUD_MARGIN, HUD_MARGIN)),
            keyboard_interactivity: if interactive {
                KeyboardInteractivity::OnDemand
            } else {
                KeyboardInteractivity::None
            },
        })
    } else {
        WindowKind::PopUp
    };
    #[cfg(not(target_os = "linux"))]
    let kind = {
        let _ = (position, namespace, use_layer_shell);
        WindowKind::PopUp
    };
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        focus: interactive,
        show: true,
        kind,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        window_decorations: Some(WindowDecorations::Client),
        ..Default::default()
    }
}

fn primary_bounds(cx: &App) -> Bounds<Pixels> {
    cx.primary_display()
        .map(|display| display.visible_bounds())
        .unwrap_or_else(|| Bounds {
            origin: point(px(0.), px(0.)),
            size: size(px(1920.), px(1080.)),
        })
}

fn close_handle(handle: AnyWindowHandle, cx: &mut App) {
    let _ = handle.update(cx, |_, window, _| {
        window.remove_window();
    });
}

impl HudManager {
    pub(crate) fn is_active(&self) -> bool {
        let gpui_active =
            self.osd.is_some() || self.osd_opening || self.cheat.is_some() || self.cheat_opening;
        #[cfg(target_os = "linux")]
        {
            gpui_active || self.gtk_hud.as_ref().is_some_and(|g| g.is_active())
        }
        #[cfg(not(target_os = "linux"))]
        {
            gpui_active
        }
    }

    pub(crate) fn poll(&mut self) {
        #[cfg(target_os = "linux")]
        if let Some(gtk_hud) = self.gtk_hud.as_mut() {
            gtk_hud.poll();
        }
    }

    pub(crate) fn using_xwayland_popup(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            is_wayland_session()
                && self.layer_shell_supported == Some(false)
                && crate::hud_gtk::GtkHud::available()
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    pub(crate) fn is_wayland_without_layer_shell(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            is_wayland_session()
                && self.layer_shell_supported == Some(false)
                && !crate::hud_gtk::GtkHud::available()
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    #[cfg(target_os = "linux")]
    fn gtk_hud(&mut self) -> Option<&mut crate::hud_gtk::GtkHud> {
        if !crate::hud_gtk::GtkHud::available() {
            return None;
        }
        Some(self.gtk_hud.get_or_insert_with(crate::hud_gtk::GtkHud::new))
    }

    fn dismiss_osd<T: 'static>(
        &mut self,
        cx: &mut Context<T>,
        get_hud: impl Fn(&mut T) -> &mut HudManager + Copy + 'static,
    ) {
        self.pending_osd = None;
        #[cfg(target_os = "linux")]
        if let Some(gtk_hud) = self.gtk_hud.as_mut() {
            gtk_hud.dismiss_osd();
        }
        if let Some((_, entity)) = self.osd.as_ref() {
            self.osd_gen += 1;
            let generation = self.osd_gen;
            entity.update(cx, |view, cx| {
                view.exiting = true;
                view.pulse = false;
                view.anim_id = view.anim_id.wrapping_add(1);
                cx.notify();
            });
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(EXIT_MS))
                    .await;
                let _ = this.update(cx, |app, cx| {
                    let hud = get_hud(app);
                    if hud.osd_gen == generation
                        && let Some((handle, _)) = hud.osd.take()
                    {
                        close_handle(handle, cx);
                    }
                });
            })
            .detach();
        }
    }

    fn dismiss_auto_cheat<T: 'static>(
        &mut self,
        cx: &mut Context<T>,
        get_hud: impl Fn(&mut T) -> &mut HudManager + Copy + 'static,
    ) {
        if self
            .pending_cheat
            .as_ref()
            .is_some_and(|(_, _, pinned, _)| !*pinned)
        {
            self.pending_cheat = None;
        }
        #[cfg(target_os = "linux")]
        if let Some(gtk_hud) = self.gtk_hud.as_mut() {
            gtk_hud.dismiss_auto_cheat();
        }
        if !self.cheat_pinned
            && let Some((_, entity)) = self.cheat.as_ref()
        {
            self.cheat_gen += 1;
            let generation = self.cheat_gen;
            entity.update(cx, |view, cx| {
                view.exiting = true;
                view.anim_id = view.anim_id.wrapping_add(1);
                cx.notify();
            });
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(EXIT_MS))
                    .await;
                let _ = this.update(cx, |app, cx| {
                    let hud = get_hud(app);
                    if hud.cheat_gen == generation
                        && !hud.cheat_pinned
                        && let Some((handle, _)) = hud.cheat.take()
                    {
                        close_handle(handle, cx);
                    }
                });
            })
            .detach();
        }
    }

    pub(crate) fn show_osd<T: 'static>(
        &mut self,
        payload: OsdPayload,
        settings: &HudSettings,
        _main_window_active: bool,
        cx: &mut Context<T>,
        get_hud: impl Fn(&mut T) -> &mut HudManager + Copy + 'static,
    ) {
        let duration = Duration::from_millis(settings.osd_duration_ms.into());
        let dark = cx.theme().is_dark();
        self.dismiss_auto_cheat(cx, get_hud);
        #[cfg(target_os = "linux")]
        if is_wayland_session() && self.layer_shell_supported == Some(false) {
            if let Some(gtk_hud) = self.gtk_hud() {
                gtk_hud.show_osd(&payload, settings, dark);
            } else {
                send_desktop_osd(&payload, settings.osd_duration_ms);
            }
            return;
        }

        self.osd_gen += 1;
        let generation = self.osd_gen;

        if let Some((_, entity)) = self.osd.as_ref() {
            let alive = self
                .osd
                .as_ref()
                .is_some_and(|(h, _)| h.update(cx, |_, _, _| ()).is_ok());
            if alive {
                let incoming = payload.clone();
                entity.update(cx, |view, cx| {
                    view.data = merge_rapid_osd(Some(&view.data), incoming);
                    view.position = settings.position;
                    view.exiting = false;
                    view.pulse = true;
                    view.anim_id = generation;
                    cx.notify();
                });
                self.schedule_osd_hide(generation, duration, cx, get_hud);
                return;
            }
            self.osd = None;
        }
        if self.osd_opening {
            let prev = self.pending_osd.as_ref().map(|(p, _)| p);
            let merged = merge_rapid_osd(prev, payload);
            self.pending_osd = Some((merged, settings.clone()));
            return;
        }

        let position = settings.position;
        let win_size = size(OSD_SIZE.width, OSD_SIZE.height + px(SLIDE_HEADROOM));
        let bounds = compute_bounds(primary_bounds(cx), win_size, position, HUD_MARGIN);
        #[cfg(target_os = "linux")]
        let try_layer_shell = is_wayland_session() && self.layer_shell_supported != Some(false);
        #[cfg(not(target_os = "linux"))]
        let try_layer_shell = false;
        let settings_for_err = settings.clone();

        self.osd_opening = true;
        let payload_for_win = merge_rapid_osd(None, payload);
        let options = overlay_options(bounds, position, "octopad-osd", false, try_layer_shell);
        cx.spawn(async move |this, cx| {
            let first_payload = payload_for_win.clone();
            let opened = cx.update(|cx| {
                let entity_slot = Rc::new(std::cell::RefCell::new(None));
                let slot_for_build = entity_slot.clone();
                let task = cx.open_window(options, move |window, cx| {
                    crate::shell::configure_hud_window(window, true);
                    let view = cx.new(|_| OsdView {
                        data: first_payload,
                        position,
                        exiting: false,
                        pulse: false,
                        anim_id: generation,
                        logo: hud_logo(),
                    });
                    *slot_for_build.borrow_mut() = Some(view.clone());
                    view
                });
                (task, entity_slot)
            });
            let result = opened.0.await;
            let built_entity = opened.1.borrow_mut().take();
            match (result, built_entity) {
                (Ok(handle), Some(entity)) => {
                    let any: AnyWindowHandle = handle.into();
                    let _ = this.update(cx, |app, cx| {
                        let hud = get_hud(app);
                        hud.osd_opening = false;
                        #[cfg(target_os = "linux")]
                        if try_layer_shell {
                            hud.layer_shell_supported = Some(true);
                        }
                        let pending = hud.pending_osd.take();
                        hud.osd = Some((any, entity.clone()));
                        if let Some((latest, latest_settings)) = pending {
                            let latest_dur =
                                Duration::from_millis(latest_settings.osd_duration_ms.into());
                            hud.osd_gen += 1;
                            let latest_gen = hud.osd_gen;
                            entity.update(cx, |view, cx| {
                                view.data = merge_rapid_osd(Some(&view.data), latest);
                                view.position = latest_settings.position;
                                view.exiting = false;
                                view.pulse = true;
                                view.anim_id = latest_gen;
                                cx.notify();
                            });
                            hud.schedule_osd_hide(latest_gen, latest_dur, cx, get_hud);
                        } else {
                            hud.schedule_osd_hide(generation, duration, cx, get_hud);
                        }
                    });
                }
                (Err(error), _) => {
                    tracing::debug!("OSD overlay open failed: {error}");
                    let _ = this.update(cx, |app, _cx| {
                        let hud = get_hud(app);
                        hud.osd_opening = false;
                        let pending = hud.pending_osd.take();
                        let (final_payload, final_settings) = match pending {
                            Some((latest, latest_settings)) => (
                                merge_rapid_osd(Some(&payload_for_win), latest),
                                latest_settings,
                            ),
                            None => (payload_for_win, settings_for_err),
                        };
                        #[cfg(target_os = "linux")]
                        if try_layer_shell {
                            hud.layer_shell_supported = Some(false);
                            if let Some(gtk_hud) = hud.gtk_hud() {
                                gtk_hud.show_osd(&final_payload, &final_settings, dark);
                            } else {
                                send_desktop_osd(&final_payload, final_settings.osd_duration_ms);
                            }
                        }
                        #[cfg(not(target_os = "linux"))]
                        let _ = (final_payload, final_settings, dark);
                    });
                }
                _ => {
                    let _ = this.update(cx, |app, _| {
                        let hud = get_hud(app);
                        hud.osd_opening = false;
                        hud.pending_osd = None;
                    });
                }
            }
        })
        .detach();
    }

    fn schedule_osd_hide<T: 'static>(
        &self,
        generation: u64,
        duration: Duration,
        cx: &mut Context<T>,
        get_hud: impl Fn(&mut T) -> &mut HudManager + Copy + 'static,
    ) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(duration).await;
            let started_exit = this
                .update(cx, |app, cx| {
                    let hud = get_hud(app);
                    if hud.osd_gen == generation
                        && let Some((_, entity)) = hud.osd.as_ref()
                    {
                        entity.update(cx, |view, cx| {
                            view.exiting = true;
                            view.anim_id = view.anim_id.wrapping_add(1);
                            cx.notify();
                        });
                        return true;
                    }
                    false
                })
                .unwrap_or(false);
            if !started_exit {
                return;
            }
            cx.background_executor()
                .timer(Duration::from_millis(EXIT_MS))
                .await;
            let _ = this.update(cx, |app, cx| {
                let hud = get_hud(app);
                if hud.osd_gen == generation
                    && let Some((handle, _)) = hud.osd.take()
                {
                    close_handle(handle, cx);
                }
            });
        })
        .detach();
    }

    pub(crate) fn show_cheat_sheet<T: 'static>(
        &mut self,
        snapshot: Arc<Snapshot>,
        mode: Option<ModeId>,
        pinned: bool,
        settings: &HudSettings,
        cx: &mut Context<T>,
        get_hud: impl Fn(&mut T) -> &mut HudManager + Copy + 'static,
    ) {
        let mode_index = mode.map(|m| m.index() as u8).unwrap_or(snapshot.mode_index);
        let duration = Duration::from_millis(settings.cheat_sheet_duration_ms.into());
        let dark = cx.theme().is_dark();
        self.dismiss_osd(cx, get_hud);
        #[cfg(target_os = "linux")]
        if is_wayland_session()
            && self.layer_shell_supported == Some(false)
            && let Some(gtk_hud) = self.gtk_hud()
        {
            gtk_hud.show_cheat_sheet(snapshot, mode_index, pinned, settings, dark);
            return;
        }
        self.cheat_gen += 1;
        let generation = self.cheat_gen;
        self.cheat_pinned = pinned;

        if let Some((handle, entity)) = self.cheat.as_ref() {
            let alive = handle.update(cx, |_, _, _| ()).is_ok();
            if alive {
                entity.update(cx, |view, cx| {
                    view.snapshot = snapshot;
                    view.mode_index = mode_index;
                    view.pinned = pinned;
                    view.position = settings.position;
                    view.exiting = false;
                    view.anim_id = generation;
                    cx.notify();
                });
                if !pinned {
                    self.schedule_cheat_hide(generation, duration, cx, get_hud);
                }
                return;
            }
            self.cheat = None;
        }
        if self.cheat_opening {
            self.pending_cheat = Some((snapshot, mode, pinned, settings.clone()));
            return;
        }

        let position = settings.position;
        let win_size = size(
            CHEAT_SHEET_SIZE.width,
            CHEAT_SHEET_SIZE.height + px(SLIDE_HEADROOM),
        );
        let bounds = compute_bounds(primary_bounds(cx), win_size, position, HUD_MARGIN);
        #[cfg(target_os = "linux")]
        let try_layer_shell = is_wayland_session() && self.layer_shell_supported != Some(false);
        #[cfg(not(target_os = "linux"))]
        let try_layer_shell = false;
        let settings_for_err = settings.clone();

        self.cheat_opening = true;
        let weak_owner = cx.weak_entity();
        let on_close: CloseFn = Rc::new(move |window, cx| {
            let _ = weak_owner.update(cx, |app, _| {
                get_hud(app).cheat = None;
            });
            window.remove_window();
        });
        let options = overlay_options(
            bounds,
            position,
            "octopad-cheatsheet",
            pinned,
            try_layer_shell,
        );
        cx.spawn(async move |this, cx| {
            let snap_a = snapshot.clone();
            let close_a = on_close.clone();
            let opened = cx.update(|cx| {
                let slot = Rc::new(std::cell::RefCell::new(None));
                let slot_b = slot.clone();
                let task = cx.open_window(options, move |window, cx| {
                    crate::shell::configure_hud_window(window, false);
                    let view = cx.new(|cx| {
                        CheatSheetView::new(snap_a, mode_index, pinned, position, close_a, cx)
                    });
                    *slot_b.borrow_mut() = Some(view.clone());
                    if pinned {
                        let fh = view.read(cx).focus.clone();
                        window.focus(&fh, cx);
                    }
                    view
                });
                (task, slot)
            });
            let result = opened.0.await;
            let ent = opened.1.borrow_mut().take();
            match (result, ent) {
                (Ok(handle), Some(entity)) => {
                    let any: AnyWindowHandle = handle.into();
                    let _ = this.update(cx, |app, cx| {
                        let hud = get_hud(app);
                        hud.cheat_opening = false;
                        #[cfg(target_os = "linux")]
                        if try_layer_shell {
                            hud.layer_shell_supported = Some(true);
                        }
                        hud.cheat = Some((any, entity));
                        if let Some((snap, m, p, s)) = hud.pending_cheat.take() {
                            hud.show_cheat_sheet(snap, m, p, &s, cx, get_hud);
                        } else if !pinned {
                            hud.schedule_cheat_hide(generation, duration, cx, get_hud);
                        }
                    });
                }
                (Err(error), _) => {
                    tracing::debug!("Cheat-sheet overlay open failed: {error}");
                    let _ = this.update(cx, |app, cx| {
                        let hud = get_hud(app);
                        hud.cheat_opening = false;
                        let pending = hud.pending_cheat.take();
                        let (final_snap, final_mode_idx, final_pinned, final_settings) =
                            match pending {
                                Some((s, m, p, cfg)) => (
                                    s,
                                    m.map(|mode| mode.index() as u8)
                                        .unwrap_or(snapshot.mode_index),
                                    p,
                                    cfg,
                                ),
                                None => (snapshot, mode_index, pinned, settings_for_err),
                            };
                        #[cfg(target_os = "linux")]
                        if try_layer_shell {
                            hud.layer_shell_supported = Some(false);
                            if let Some(gtk_hud) = hud.gtk_hud() {
                                gtk_hud.show_cheat_sheet(
                                    final_snap,
                                    final_mode_idx,
                                    final_pinned,
                                    &final_settings,
                                    dark,
                                );
                                return;
                            }
                            let fallback = overlay_options(
                                bounds,
                                position,
                                "octopad-cheatsheet",
                                final_pinned,
                                false,
                            );
                            cx.spawn(async move |this, cx| {
                                let opened = cx.update(|cx| {
                                    let slot = Rc::new(std::cell::RefCell::new(None));
                                    let slot_b = slot.clone();
                                    let task = cx.open_window(fallback, move |window, cx| {
                                        crate::shell::configure_hud_window(window, false);
                                        let view = cx.new(|cx| {
                                            CheatSheetView::new(
                                                final_snap,
                                                final_mode_idx,
                                                final_pinned,
                                                position,
                                                on_close,
                                                cx,
                                            )
                                        });
                                        *slot_b.borrow_mut() = Some(view.clone());
                                        if final_pinned {
                                            let fh = view.read(cx).focus.clone();
                                            window.focus(&fh, cx);
                                        }
                                        view
                                    });
                                    (task, slot)
                                });
                                let res = opened.0.await;
                                let ent = opened.1.borrow_mut().take();
                                if let (Ok(h), Some(e)) = (res, ent) {
                                    let _ = this.update(cx, |app, cx| {
                                        let hud = get_hud(app);
                                        hud.cheat = Some((h.into(), e));
                                        if !final_pinned {
                                            hud.schedule_cheat_hide(
                                                generation, duration, cx, get_hud,
                                            );
                                        }
                                    });
                                }
                            })
                            .detach();
                        }
                        #[cfg(not(target_os = "linux"))]
                        let _ = (
                            cx,
                            final_snap,
                            final_mode_idx,
                            final_pinned,
                            final_settings,
                            dark,
                            on_close,
                        );
                    });
                }
                _ => {
                    let _ = this.update(cx, |app, _| get_hud(app).cheat_opening = false);
                }
            }
        })
        .detach();
    }

    fn schedule_cheat_hide<T: 'static>(
        &self,
        generation: u64,
        duration: Duration,
        cx: &mut Context<T>,
        get_hud: impl Fn(&mut T) -> &mut HudManager + Copy + 'static,
    ) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(duration).await;
            let started_exit = this
                .update(cx, |app, cx| {
                    let hud = get_hud(app);
                    if hud.cheat_gen == generation
                        && !hud.cheat_pinned
                        && let Some((_, entity)) = hud.cheat.as_ref()
                    {
                        entity.update(cx, |view, cx| {
                            view.exiting = true;
                            view.anim_id = view.anim_id.wrapping_add(1);
                            cx.notify();
                        });
                        return true;
                    }
                    false
                })
                .unwrap_or(false);
            if !started_exit {
                return;
            }
            cx.background_executor()
                .timer(Duration::from_millis(EXIT_MS))
                .await;
            let _ = this.update(cx, |app, cx| {
                let hud = get_hud(app);
                if hud.cheat_gen == generation
                    && !hud.cheat_pinned
                    && let Some((handle, _)) = hud.cheat.take()
                {
                    close_handle(handle, cx);
                }
            });
        })
        .detach();
    }

    pub(crate) fn toggle_cheat_sheet<T: 'static>(
        &mut self,
        snapshot: Arc<Snapshot>,
        settings: &HudSettings,
        cx: &mut Context<T>,
        get_hud: impl Fn(&mut T) -> &mut HudManager + Copy + 'static,
    ) {
        if let Some((handle, _)) = self.cheat.take() {
            close_handle(handle, cx);
            self.cheat_pinned = false;
            return;
        }
        #[cfg(target_os = "linux")]
        if is_wayland_session() && self.layer_shell_supported == Some(false) {
            let dark = cx.theme().is_dark();
            if let Some(gtk_hud) = self.gtk_hud() {
                gtk_hud.toggle_cheat_sheet(snapshot, settings, dark);
                return;
            }
        }
        self.show_cheat_sheet(snapshot, None, true, settings, cx, get_hud);
    }

    pub(crate) fn sync_snapshot(&mut self, snapshot: Arc<Snapshot>, cx: &mut App) {
        #[cfg(target_os = "linux")]
        if let Some(gtk_hud) = self.gtk_hud.as_mut() {
            let dark = cx.theme().is_dark();
            gtk_hud.sync_snapshot(snapshot.clone(), dark);
        }
        if let Some((handle, entity)) = self.cheat.as_ref() {
            if handle.update(cx, |_, _, _| ()).is_err() {
                self.cheat = None;
                return;
            }
            let pinned = self.cheat_pinned;
            entity.update(cx, |view, cx| {
                view.snapshot = snapshot.clone();
                if !pinned {
                    view.mode_index = snapshot
                        .device
                        .pad_mode
                        .map(|m| m.index() as u8)
                        .unwrap_or(snapshot.mode_index);
                }
                cx.notify();
            });
        }
    }

    pub(crate) fn close_all(&mut self, cx: &mut App) {
        #[cfg(target_os = "linux")]
        if let Some(gtk_hud) = self.gtk_hud.as_mut() {
            gtk_hud.close_all();
        }
        if let Some((handle, _)) = self.osd.take() {
            close_handle(handle, cx);
        }
        if let Some((handle, _)) = self.cheat.take() {
            close_handle(handle, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use octopad_core::config::TriggerSlot;

    #[::core::prelude::v1::test]
    fn compute_bounds_places_compact_overlays_at_all_six_positions_and_clamps() {
        let screen = Bounds {
            origin: point(px(0.), px(0.)),
            size: size(px(1920.), px(1080.)),
        };
        let margin = HUD_MARGIN;

        assert_eq!(
            compute_bounds(screen, OSD_SIZE, HudPosition::TopLeft, margin).origin,
            point(px(16.), px(16.))
        );
        assert_eq!(
            compute_bounds(screen, OSD_SIZE, HudPosition::TopCenter, margin).origin,
            point(px(842.), px(16.))
        );
        assert_eq!(
            compute_bounds(screen, OSD_SIZE, HudPosition::TopRight, margin).origin,
            point(px(1668.), px(16.))
        );
        assert_eq!(
            compute_bounds(screen, OSD_SIZE, HudPosition::BottomLeft, margin).origin,
            point(px(16.), px(1020.))
        );
        assert_eq!(
            compute_bounds(screen, OSD_SIZE, HudPosition::BottomCenter, margin).origin,
            point(px(842.), px(1020.))
        );
        assert_eq!(
            compute_bounds(screen, OSD_SIZE, HudPosition::BottomRight, margin).origin,
            point(px(1668.), px(1020.))
        );
        assert_eq!(
            compute_bounds(screen, CHEAT_SHEET_SIZE, HudPosition::BottomLeft, margin).origin,
            point(px(16.), px(868.))
        );

        let tiny = Bounds {
            origin: point(px(10.), px(10.)),
            size: size(px(100.), px(30.)),
        };
        assert_eq!(
            compute_bounds(tiny, OSD_SIZE, HudPosition::BottomRight, margin).origin,
            point(px(10.), px(10.))
        );
    }

    #[::core::prelude::v1::test]
    fn resolve_osd_icon_distinguishes_semantic_states() {
        assert_eq!(
            resolve_osd_icon(HudKind::Action, Some("mic_toggle_mute"), "Microphone muted"),
            HudIcon::MicOff
        );
        assert_eq!(
            resolve_osd_icon(
                HudKind::Action,
                Some("mic_toggle_mute"),
                "Microphone unmuted"
            ),
            HudIcon::Mic
        );
        assert_eq!(
            resolve_osd_icon(HudKind::Action, Some("volume_up_5"), "Volume 70%"),
            HudIcon::VolumeUp
        );
        assert_eq!(
            resolve_osd_icon(HudKind::Action, Some("volume_down_5"), "Volume 65%"),
            HudIcon::VolumeDown
        );
        assert_eq!(
            resolve_osd_icon(HudKind::Action, Some("volume_toggle_mute"), "Speaker muted"),
            HudIcon::VolumeMute
        );
        assert_eq!(
            resolve_osd_icon(HudKind::Action, Some("monitor_input"), "DisplayPort-1"),
            HudIcon::Monitor
        );
        assert_eq!(
            resolve_osd_icon(HudKind::Layer, None, "Home Assistant Mode"),
            HudIcon::Layers
        );
        assert_eq!(
            resolve_osd_icon(HudKind::Host, None, "Active host switched"),
            HudIcon::SwitchHost
        );
        assert_eq!(
            resolve_osd_icon(HudKind::Preset, None, "Work"),
            HudIcon::OctoPad
        );
        assert_eq!(
            resolve_osd_icon(HudKind::Error, Some("ha_webhook"), "timeout"),
            HudIcon::Alert
        );
    }

    #[::core::prelude::v1::test]
    fn cheat_sheet_tile_handles_b1_unbound_and_redacts_text() {
        let b1 = Button::default();
        let tile = cheat_sheet_tile(&b1, 0);
        assert!(!tile.empty);
        assert_eq!(tile.icon, Some(HudIcon::Layers));
        assert_eq!(tile.label, "Pad control");
        assert!(tile.secondary.unwrap().contains("Switch"));

        let empty = cheat_sheet_tile(&Button::default(), 5);
        assert!(empty.empty);
        assert_eq!(empty.icon, None);
        assert!(empty.label.is_empty());

        let mut b2 = Button {
            label: "Login".into(),
            ..Button::default()
        };
        *b2.slot_mut(Trigger::Single) =
            TriggerSlot::from_actions(vec![Action::new("text").with("text", "secret-pw")]);
        *b2.slot_mut(Trigger::Double) = TriggerSlot::from_actions(vec![
            Action::new("system_action").with("presetId", "lock_screen"),
        ]);
        let tile = cheat_sheet_tile(&b2, 1);
        assert!(!tile.empty);
        assert_eq!(tile.icon, Some(HudIcon::Type));
        assert_eq!(tile.label, "Login");
        assert_eq!(tile.secondary.as_deref(), Some("2× Lock"));
        assert!(!format!("{tile:?}").contains("secret-pw"));
    }

    #[::core::prelude::v1::test]
    fn easing_and_slide_direction_behave_as_expected() {
        assert_eq!(ease_out_quart(0.0), 0.0);
        assert_eq!(ease_out_quart(1.0), 1.0);
        assert!(ease_out_quart(0.5) > 0.9, "quart ease-out settles fast");
        assert_eq!(ease_in_cubic(0.0), 0.0);
        assert_eq!(ease_in_cubic(1.0), 1.0);
        assert!(ease_in_cubic(0.5) < 0.2, "cubic ease-in accelerates out");
        assert_eq!(slide_direction(HudPosition::TopLeft), -1);
        assert_eq!(slide_direction(HudPosition::BottomLeft), 1);
    }

    #[::core::prelude::v1::test]
    fn merge_rapid_osd_replaces_different_payload_and_counts_identical_repeats() {
        let mk = |detail: &str, key_hint: Option<&str>| OsdPayload {
            kind: HudKind::Action,
            icon: HudIcon::VolumeUp,
            detail: detail.into(),
            key_hint: key_hint.map(str::to_string),
            repeat: 1,
        };
        let p1 = merge_rapid_osd(None, mk("Volume 55%", Some("B5")));
        assert_eq!(p1.repeat, 1);

        // Changing value replaces cleanly without stacking repeat counter.
        let p2 = merge_rapid_osd(Some(&p1), mk("Volume 60%", Some("B5")));
        assert_eq!(p2.detail, "Volume 60%");
        assert_eq!(p2.repeat, 1);

        // Identical consecutive events increment repeat counter.
        let p3 = merge_rapid_osd(Some(&p2), mk("Next track", Some("B3")));
        let p4 = merge_rapid_osd(Some(&p3), mk("Next track", Some("B3")));
        let p5 = merge_rapid_osd(Some(&p4), mk("Next track", Some("B3")));
        assert_eq!((p3.repeat, p4.repeat, p5.repeat), (1, 2, 3));

        // Different key resets repeat counter.
        let p6 = merge_rapid_osd(Some(&p5), mk("Next track", Some("B4")));
        assert_eq!(p6.repeat, 1);
    }

    #[::core::prelude::v1::test]
    fn format_osd_right_hint_combines_key_and_repeat_count() {
        assert_eq!(format_osd_right_hint(None, 1), None);
        assert_eq!(format_osd_right_hint(Some("B4"), 1).as_deref(), Some("B4"));
        assert_eq!(
            format_osd_right_hint(Some("B4"), 3).as_deref(),
            Some("B4 ×3")
        );
        assert_eq!(format_osd_right_hint(None, 2).as_deref(), Some("×2"));
    }
}
