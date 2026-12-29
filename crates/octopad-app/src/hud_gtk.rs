//! Linux X11 / XWayland HUD overlays rendered as transparent GTK3
//! `WindowType::Popup` (override-redirect) windows with crisp Cairo vector
//! icons, minimalist hardware styling, and 60 fps enter/update/exit animations.

use std::cell::Cell;
use std::f64::consts::PI;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gtk::prelude::*;
use gtk::{cairo, gdk, glib, pango};
use octopad_core::{HudKind, HudPosition, HudSettings, Snapshot};

use crate::hud::{
    ENTER_MS, EXIT_MS, HudIcon, OsdPayload, PULSE_MS, cheat_sheet_tile, ease_in_cubic,
    ease_out_quart, format_osd_right_hint, merge_rapid_osd, slide_direction,
};

pub(crate) const OSD_W: i32 = 236;
pub(crate) const OSD_H: i32 = 44;
pub(crate) const CHEAT_W: i32 = 464;
pub(crate) const CHEAT_H: i32 = 196;
pub(crate) const MARGIN: i32 = 16;

const ENTER_SLIDE_PX: f64 = 12.0;
const EXIT_SLIDE_PX: f64 = 8.0;
const PULSE_NUDGE_PX: f64 = 3.0;

const ACTION_NONE: u8 = 0;
const ACTION_CLOSE: u8 = 1;
const ACTION_FLIP_LAYER: u8 = 2;

/// Compute `(x, y)` inside `workarea = (wx, wy, ww, wh)` for all 6 HUD
/// positions, clamped so the window never leaves the workarea.
pub(crate) fn compute_gtk_origin(
    workarea: (i32, i32, i32, i32),
    size: (i32, i32),
    position: HudPosition,
    margin: i32,
) -> (i32, i32) {
    let (wx, wy, ww, wh) = workarea;
    let (w, h) = size;
    let min_x = wx;
    let max_x = (wx + ww - w).max(min_x);
    let min_y = wy;
    let max_y = (wy + wh - h).max(min_y);

    let x = match position {
        HudPosition::TopLeft | HudPosition::BottomLeft => wx + margin,
        HudPosition::TopCenter | HudPosition::BottomCenter => wx + (ww - w) / 2,
        HudPosition::TopRight | HudPosition::BottomRight => wx + ww - w - margin,
    }
    .clamp(min_x, max_x);

    let y = match position {
        HudPosition::TopLeft | HudPosition::TopCenter | HudPosition::TopRight => wy + margin,
        HudPosition::BottomLeft | HudPosition::BottomCenter | HudPosition::BottomRight => {
            wy + wh - h - margin
        }
    }
    .clamp(min_y, max_y);

    (x, y)
}

fn primary_workarea() -> (i32, i32, i32, i32) {
    let Some(display) = gdk::Display::default() else {
        return (0, 0, 1920, 1080);
    };
    let monitor = display.primary_monitor().or_else(|| display.monitor(0));
    match monitor {
        Some(m) => {
            let wa = m.workarea();
            (wa.x(), wa.y(), wa.width(), wa.height())
        }
        None => (0, 0, 1920, 1080),
    }
}

fn pump_gtk() {
    while gtk::events_pending() {
        gtk::main_iteration_do(false);
    }
}

fn css_for_theme(dark: bool) -> &'static str {
    if dark {
        r#"
.octopad-hud-win { background: transparent; }
.octopad-osd-card {
    background-color: rgba(18, 19, 23, 0.95);
    border: 1px solid rgba(255, 255, 255, 0.08);
    border-radius: 13px;
    padding: 0 12px;
}
.octopad-osd-detail {
    color: #f1f2f6;
    font-size: 13px;
    font-weight: 500;
}
.octopad-osd-hint {
    color: #858b99;
    font-size: 10.5px;
    font-weight: 500;
}

.octopad-cheat-panel {
    background-color: rgba(18, 19, 23, 0.95);
    border: 1px solid rgba(255, 255, 255, 0.08);
    border-radius: 16px;
    padding: 10px;
}
.octopad-cheat-layer {
    background: transparent;
    border: none;
    border-radius: 6px;
    color: #f1f2f6;
    font-size: 12px;
    font-weight: 600;
    padding: 1px 4px;
    min-height: 0;
    min-width: 0;
    box-shadow: none;
}
.octopad-cheat-layer:hover { background-color: rgba(255, 255, 255, 0.06); }
.octopad-cheat-host { color: #858b99; font-size: 10.5px; }
.octopad-cheat-close {
    background: transparent;
    border: none;
    border-radius: 6px;
    padding: 2px;
    min-height: 0;
    min-width: 0;
    box-shadow: none;
}
.octopad-cheat-close:hover { background-color: rgba(255, 255, 255, 0.08); }
.octopad-tile {
    background-color: #1b1d24;
    border: 1px solid rgba(255, 255, 255, 0.07);
    border-radius: 10px;
    padding: 7px 8px;
}
.octopad-tile-lit {
    background-color: #1b1d24;
    border: 1.5px solid #8b7bff;
    border-radius: 10px;
    padding: 6.5px 7.5px;
}
.octopad-tile-empty {
    background-color: rgba(27, 29, 36, 0.42);
    border: 1px solid rgba(255, 255, 255, 0.04);
    border-radius: 10px;
    padding: 7px 8px;
}
.octopad-tile-num { color: #858b99; font-size: 10px; font-weight: 500; }
.octopad-tile-label { color: #f1f2f6; font-size: 11px; font-weight: 500; }
.octopad-tile-sec { color: #858b99; font-size: 9.5px; }
"#
    } else {
        r#"
.octopad-hud-win { background: transparent; }
.octopad-osd-card {
    background-color: rgba(245, 246, 248, 0.96);
    border: 1px solid rgba(17, 24, 39, 0.09);
    border-radius: 13px;
    padding: 0 12px;
}
.octopad-osd-detail {
    color: #14161c;
    font-size: 13px;
    font-weight: 500;
}
.octopad-osd-hint {
    color: #687082;
    font-size: 10.5px;
    font-weight: 500;
}

.octopad-cheat-panel {
    background-color: rgba(245, 246, 248, 0.96);
    border: 1px solid rgba(17, 24, 39, 0.09);
    border-radius: 16px;
    padding: 10px;
}
.octopad-cheat-layer {
    background: transparent;
    border: none;
    border-radius: 6px;
    color: #14161c;
    font-size: 12px;
    font-weight: 600;
    padding: 1px 4px;
    min-height: 0;
    min-width: 0;
    box-shadow: none;
}
.octopad-cheat-layer:hover { background-color: rgba(17, 24, 39, 0.06); }
.octopad-cheat-host { color: #687082; font-size: 10.5px; }
.octopad-cheat-close {
    background: transparent;
    border: none;
    border-radius: 6px;
    padding: 2px;
    min-height: 0;
    min-width: 0;
    box-shadow: none;
}
.octopad-cheat-close:hover { background-color: rgba(17, 24, 39, 0.08); }
.octopad-tile {
    background-color: #ffffff;
    border: 1px solid rgba(17, 24, 39, 0.08);
    border-radius: 10px;
    padding: 7px 8px;
}
.octopad-tile-lit {
    background-color: #ffffff;
    border: 1.5px solid #6c5ce7;
    border-radius: 10px;
    padding: 6.5px 7.5px;
}
.octopad-tile-empty {
    background-color: rgba(255, 255, 255, 0.45);
    border: 1px solid rgba(17, 24, 39, 0.04);
    border-radius: 10px;
    padding: 7px 8px;
}
.octopad-tile-num { color: #687082; font-size: 10px; font-weight: 500; }
.octopad-tile-label { color: #14161c; font-size: 11px; font-weight: 500; }
.octopad-tile-sec { color: #687082; font-size: 9.5px; }
"#
    }
}

fn ink_rgba(dark: bool) -> (f64, f64, f64, f64) {
    if dark {
        (0.945, 0.949, 0.965, 1.0)
    } else {
        (0.078, 0.086, 0.110, 1.0)
    }
}

fn muted_rgba(dark: bool) -> (f64, f64, f64, f64) {
    if dark {
        (0.522, 0.545, 0.600, 1.0)
    } else {
        (0.408, 0.439, 0.510, 1.0)
    }
}

fn err_rgba(dark: bool) -> (f64, f64, f64, f64) {
    if dark {
        (0.973, 0.443, 0.443, 1.0)
    } else {
        (0.863, 0.149, 0.149, 1.0)
    }
}

fn rounded_rect(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w * 0.5).min(h * 0.5);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
    cr.arc(x + r, y + h - r, r, PI / 2.0, PI);
    cr.arc(x + r, y + r, r, PI, 3.0 * PI / 2.0);
    cr.close_path();
}

/// Draw crisp Lucide-style vector icon on a 24x24 logical grid.
fn draw_icon(
    cr: &cairo::Context,
    icon: HudIcon,
    size: f64,
    color: (f64, f64, f64, f64),
    dark: bool,
) {
    let s = size / 24.0;
    let _ = cr.save();
    cr.scale(s, s);
    cr.set_line_width(1.9);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_join(cairo::LineJoin::Round);
    cr.set_source_rgba(color.0, color.1, color.2, color.3);

    match icon {
        HudIcon::OctoPad => {
            // Authentic miniature OctoPad chassis + top LED bar + 2x4 keycaps.
            rounded_rect(cr, 1.5, 3.5, 21.0, 17.0, 3.5);
            if dark {
                cr.set_source_rgba(0.11, 0.12, 0.15, 1.0);
            } else {
                cr.set_source_rgba(0.08, 0.09, 0.12, 1.0);
            }
            let _ = cr.fill_preserve();
            cr.set_source_rgba(0.45, 0.47, 0.53, 0.7);
            cr.set_line_width(1.0);
            let _ = cr.stroke();
            rounded_rect(cr, 5.0, 5.8, 14.0, 1.5, 0.75);
            cr.set_source_rgba(0.545, 0.482, 1.0, 0.95);
            let _ = cr.fill();
            cr.set_source_rgba(0.95, 0.95, 0.97, 0.96);
            for row in 0..2 {
                for col in 0..4 {
                    rounded_rect(
                        cr,
                        3.7 + col as f64 * 4.4,
                        9.2 + row as f64 * 4.8,
                        3.4,
                        3.8,
                        0.9,
                    );
                    let _ = cr.fill();
                }
            }
        }
        HudIcon::Layers => {
            cr.move_to(12.0, 3.0);
            cr.line_to(21.0, 7.5);
            cr.line_to(12.0, 12.0);
            cr.line_to(3.0, 7.5);
            cr.close_path();
            let _ = cr.stroke();
            cr.move_to(3.0, 12.0);
            cr.line_to(12.0, 16.5);
            cr.line_to(21.0, 12.0);
            let _ = cr.stroke();
            cr.move_to(3.0, 16.5);
            cr.line_to(12.0, 21.0);
            cr.line_to(21.0, 16.5);
            let _ = cr.stroke();
        }
        HudIcon::SwitchHost => {
            rounded_rect(cr, 2.5, 4.0, 14.0, 10.0, 2.0);
            let _ = cr.stroke();
            cr.move_to(6.0, 18.0);
            cr.line_to(12.0, 18.0);
            cr.move_to(9.5, 14.0);
            cr.line_to(9.5, 18.0);
            let _ = cr.stroke();
            rounded_rect(cr, 15.0, 10.0, 6.5, 10.5, 1.5);
            let _ = cr.stroke();
        }
        HudIcon::Alert => {
            cr.arc(12.0, 12.0, 9.5, 0.0, 2.0 * PI);
            let _ = cr.stroke();
            cr.move_to(12.0, 7.5);
            cr.line_to(12.0, 12.8);
            let _ = cr.stroke();
            cr.arc(12.0, 16.3, 0.9, 0.0, 2.0 * PI);
            let _ = cr.fill();
        }
        HudIcon::Mic | HudIcon::MicOff => {
            rounded_rect(cr, 9.0, 3.0, 6.0, 10.5, 3.0);
            let _ = cr.stroke();
            cr.arc(12.0, 11.0, 6.0, 0.0, PI);
            let _ = cr.stroke();
            cr.move_to(12.0, 17.0);
            cr.line_to(12.0, 21.0);
            cr.move_to(8.5, 21.0);
            cr.line_to(15.5, 21.0);
            let _ = cr.stroke();
            if icon == HudIcon::MicOff {
                cr.move_to(3.5, 3.5);
                cr.line_to(20.5, 20.5);
                let _ = cr.stroke();
            }
        }
        HudIcon::VolumeUp | HudIcon::VolumeDown | HudIcon::VolumeMute => {
            cr.move_to(11.0, 5.0);
            cr.line_to(6.0, 9.0);
            cr.line_to(3.0, 9.0);
            cr.line_to(3.0, 15.0);
            cr.line_to(6.0, 15.0);
            cr.line_to(11.0, 19.0);
            cr.close_path();
            let _ = cr.stroke();
            match icon {
                HudIcon::VolumeUp => {
                    cr.arc(12.0, 12.0, 4.5, -0.75, 0.75);
                    let _ = cr.stroke();
                    cr.new_sub_path();
                    cr.arc(12.0, 12.0, 8.2, -0.75, 0.75);
                    let _ = cr.stroke();
                }
                HudIcon::VolumeDown => {
                    cr.arc(12.0, 12.0, 4.8, -0.75, 0.75);
                    let _ = cr.stroke();
                }
                _ => {
                    cr.move_to(16.0, 9.0);
                    cr.line_to(21.5, 14.5);
                    cr.move_to(21.5, 9.0);
                    cr.line_to(16.0, 14.5);
                    let _ = cr.stroke();
                }
            }
        }
        HudIcon::Play => {
            cr.move_to(7.0, 4.5);
            cr.line_to(19.0, 12.0);
            cr.line_to(7.0, 19.5);
            cr.close_path();
            let _ = cr.stroke();
        }
        HudIcon::SkipNext => {
            cr.move_to(5.0, 5.0);
            cr.line_to(15.0, 12.0);
            cr.line_to(5.0, 19.0);
            cr.close_path();
            let _ = cr.stroke();
            cr.move_to(19.0, 5.5);
            cr.line_to(19.0, 18.5);
            let _ = cr.stroke();
        }
        HudIcon::SkipPrev => {
            cr.move_to(19.0, 5.0);
            cr.line_to(9.0, 12.0);
            cr.line_to(19.0, 19.0);
            cr.close_path();
            let _ = cr.stroke();
            cr.move_to(5.0, 5.5);
            cr.line_to(5.0, 18.5);
            let _ = cr.stroke();
        }
        HudIcon::Music => {
            cr.move_to(9.0, 17.5);
            cr.line_to(9.0, 5.5);
            cr.line_to(20.0, 3.5);
            cr.line_to(20.0, 15.5);
            let _ = cr.stroke();
            cr.arc(6.5, 17.5, 2.5, 0.0, 2.0 * PI);
            let _ = cr.stroke();
            cr.new_sub_path();
            cr.arc(17.5, 15.5, 2.5, 0.0, 2.0 * PI);
            let _ = cr.stroke();
        }
        HudIcon::Monitor => {
            rounded_rect(cr, 2.5, 3.5, 19.0, 13.0, 2.2);
            let _ = cr.stroke();
            cr.move_to(8.0, 20.5);
            cr.line_to(16.0, 20.5);
            cr.move_to(12.0, 16.5);
            cr.line_to(12.0, 20.5);
            let _ = cr.stroke();
        }
        HudIcon::Sun => {
            cr.arc(12.0, 12.0, 4.0, 0.0, 2.0 * PI);
            let _ = cr.stroke();
            for i in 0..8 {
                let angle = (i as f64) * PI / 4.0;
                cr.move_to(12.0 + 7.2 * angle.cos(), 12.0 + 7.2 * angle.sin());
                cr.line_to(12.0 + 9.6 * angle.cos(), 12.0 + 9.6 * angle.sin());
            }
            let _ = cr.stroke();
        }
        HudIcon::Globe => {
            cr.arc(12.0, 12.0, 8.5, 0.0, 2.0 * PI);
            let _ = cr.stroke();
            cr.move_to(3.5, 12.0);
            cr.line_to(20.5, 12.0);
            cr.move_to(12.0, 3.5);
            cr.curve_to(8.5, 7.5, 8.5, 16.5, 12.0, 20.5);
            cr.move_to(12.0, 3.5);
            cr.curve_to(15.5, 7.5, 15.5, 16.5, 12.0, 20.5);
            let _ = cr.stroke();
        }
        HudIcon::Send => {
            cr.move_to(21.0, 3.5);
            cr.line_to(10.0, 14.5);
            cr.move_to(21.0, 3.5);
            cr.line_to(14.5, 20.5);
            cr.line_to(10.0, 14.5);
            cr.line_to(3.5, 9.5);
            cr.close_path();
            let _ = cr.stroke();
        }
        HudIcon::ClipboardPaste => {
            rounded_rect(cr, 5.0, 5.0, 14.0, 16.0, 2.0);
            let _ = cr.stroke();
            rounded_rect(cr, 9.0, 3.0, 6.0, 3.5, 1.0);
            let _ = cr.stroke();
            cr.move_to(8.5, 11.5);
            cr.line_to(15.5, 11.5);
            cr.move_to(8.5, 15.5);
            cr.line_to(13.0, 15.5);
            let _ = cr.stroke();
        }
        HudIcon::House => {
            cr.move_to(3.0, 10.5);
            cr.line_to(12.0, 3.0);
            cr.line_to(21.0, 10.5);
            let _ = cr.stroke();
            cr.move_to(5.5, 9.0);
            cr.line_to(5.5, 20.5);
            cr.line_to(18.5, 20.5);
            cr.line_to(18.5, 9.0);
            let _ = cr.stroke();
            cr.move_to(9.5, 20.5);
            cr.line_to(9.5, 14.0);
            cr.line_to(14.5, 14.0);
            cr.line_to(14.5, 20.5);
            let _ = cr.stroke();
        }
        HudIcon::Webhook => {
            cr.arc(12.0, 6.5, 3.0, 0.0, 2.0 * PI);
            let _ = cr.stroke();
            cr.new_sub_path();
            cr.arc(6.5, 17.0, 3.0, 0.0, 2.0 * PI);
            let _ = cr.stroke();
            cr.new_sub_path();
            cr.arc(17.5, 17.0, 3.0, 0.0, 2.0 * PI);
            let _ = cr.stroke();
            cr.move_to(10.5, 9.0);
            cr.line_to(7.8, 14.2);
            cr.move_to(13.5, 9.0);
            cr.line_to(16.2, 14.2);
            let _ = cr.stroke();
        }
        HudIcon::Terminal => {
            rounded_rect(cr, 3.0, 4.0, 18.0, 16.0, 2.4);
            let _ = cr.stroke();
            cr.move_to(7.0, 9.5);
            cr.line_to(10.5, 12.5);
            cr.line_to(7.0, 15.5);
            cr.move_to(12.5, 15.5);
            cr.line_to(17.0, 15.5);
            let _ = cr.stroke();
        }
        HudIcon::Screenshot => {
            rounded_rect(cr, 2.5, 6.5, 19.0, 13.0, 2.2);
            let _ = cr.stroke();
            cr.move_to(7.5, 6.5);
            cr.line_to(9.5, 4.0);
            cr.line_to(14.5, 4.0);
            cr.line_to(16.5, 6.5);
            let _ = cr.stroke();
            cr.new_sub_path();
            cr.arc(12.0, 13.0, 3.2, 0.0, 2.0 * PI);
            let _ = cr.stroke();
        }
        HudIcon::Lock => {
            rounded_rect(cr, 4.5, 10.5, 15.0, 10.0, 2.2);
            let _ = cr.stroke();
            cr.new_sub_path();
            cr.arc(12.0, 10.5, 4.5, PI, 2.0 * PI);
            let _ = cr.stroke();
        }
        HudIcon::Keyboard => {
            rounded_rect(cr, 2.5, 5.5, 19.0, 13.0, 2.2);
            let _ = cr.stroke();
            for (x, y) in [(6.5, 10.0), (10.5, 10.0), (14.5, 10.0), (17.5, 10.0)] {
                cr.move_to(x, y);
                cr.line_to(x + 0.1, y);
            }
            cr.move_to(7.0, 14.5);
            cr.line_to(17.0, 14.5);
            let _ = cr.stroke();
        }
        HudIcon::Type => {
            cr.move_to(5.0, 6.0);
            cr.line_to(5.0, 4.5);
            cr.line_to(19.0, 4.5);
            cr.line_to(19.0, 6.0);
            cr.move_to(12.0, 4.5);
            cr.line_to(12.0, 19.5);
            cr.move_to(8.5, 19.5);
            cr.line_to(15.5, 19.5);
            let _ = cr.stroke();
        }
        HudIcon::AppWindow => {
            rounded_rect(cr, 2.5, 4.0, 19.0, 16.0, 2.2);
            let _ = cr.stroke();
            cr.move_to(2.5, 9.0);
            cr.line_to(21.5, 9.0);
            let _ = cr.stroke();
        }
        HudIcon::Timer => {
            cr.arc(12.0, 13.5, 7.5, 0.0, 2.0 * PI);
            let _ = cr.stroke();
            cr.move_to(9.5, 3.0);
            cr.line_to(14.5, 3.0);
            cr.move_to(12.0, 13.5);
            cr.line_to(15.5, 10.5);
            let _ = cr.stroke();
        }
        HudIcon::Zap => {
            cr.move_to(13.0, 2.5);
            cr.line_to(4.5, 13.5);
            cr.line_to(12.0, 13.5);
            cr.line_to(11.0, 21.5);
            cr.line_to(19.5, 10.5);
            cr.line_to(12.0, 10.5);
            cr.close_path();
            let _ = cr.stroke();
        }
    }
    let _ = cr.restore();
}

fn icon_widget(
    icon: HudIcon,
    size: i32,
    color: (f64, f64, f64, f64),
    dark: bool,
) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_size_request(size, size);
    area.set_valign(gtk::Align::Center);
    area.set_halign(gtk::Align::Center);
    let sz = size as f64;
    area.connect_draw(move |_, cr| {
        draw_icon(cr, icon, sz, color, dark);
        glib::Propagation::Stop
    });
    area
}

fn close_icon_widget(size: i32, color: (f64, f64, f64, f64)) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_size_request(size, size);
    let sz = size as f64;
    area.connect_draw(move |_, cr| {
        let s = sz / 16.0;
        let _ = cr.save();
        cr.scale(s, s);
        cr.set_line_width(1.6);
        cr.set_line_cap(cairo::LineCap::Round);
        cr.set_source_rgba(color.0, color.1, color.2, color.3);
        cr.move_to(4.0, 4.0);
        cr.line_to(12.0, 12.0);
        cr.move_to(12.0, 4.0);
        cr.line_to(4.0, 12.0);
        let _ = cr.stroke();
        let _ = cr.restore();
        glib::Propagation::Stop
    });
    area
}

fn create_popup_window(click_through: bool) -> gtk::Window {
    let win = gtk::Window::new(gtk::WindowType::Popup);
    win.style_context().add_class("octopad-hud-win");
    win.set_app_paintable(true);
    win.set_decorated(false);
    win.set_accept_focus(false);
    win.set_keep_above(true);
    win.set_skip_taskbar_hint(true);
    win.set_skip_pager_hint(true);
    win.set_type_hint(gdk::WindowTypeHint::Notification);
    if let Some(screen) = gtk::prelude::WidgetExt::screen(&win)
        && let Some(visual) = screen.rgba_visual()
    {
        win.set_visual(Some(&visual));
    }
    win.connect_draw(|_, cr| {
        cr.set_operator(cairo::Operator::Source);
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.0);
        let _ = cr.paint();
        glib::Propagation::Proceed
    });
    if click_through {
        win.connect_realize(|w| {
            let empty = cairo::Region::create();
            w.input_shape_combine_region(Some(&empty));
        });
    }
    win
}

fn clear_children(win: &gtk::Window) {
    for child in win.children() {
        win.remove(&child);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AnimPhase {
    Hidden,
    Entering,
    Visible,
    Exiting,
}

struct PopupAnim {
    phase: AnimPhase,
    started_at: Instant,
    pulse_at: Option<Instant>,
    base_pos: (i32, i32),
    slide_sign: i32,
}

impl Default for PopupAnim {
    fn default() -> Self {
        Self {
            phase: AnimPhase::Hidden,
            started_at: Instant::now(),
            pulse_at: None,
            base_pos: (0, 0),
            slide_sign: 1,
        }
    }
}

impl PopupAnim {
    fn start_show(&mut self, win: &gtk::Window, base_pos: (i32, i32), slide_sign: i32) {
        let now = Instant::now();
        self.base_pos = base_pos;
        self.slide_sign = slide_sign;
        match self.phase {
            AnimPhase::Hidden => {
                let start_y = base_pos.1 + (slide_sign as f64 * ENTER_SLIDE_PX).round() as i32;
                win.set_opacity(0.0);
                win.move_(base_pos.0, start_y);
                win.show_all();
                // Second move after show_all guarantees exact placement under XWayland.
                win.move_(base_pos.0, start_y);
                self.phase = AnimPhase::Entering;
                self.started_at = now;
                self.pulse_at = None;
            }
            AnimPhase::Entering => {
                win.show_all();
                self.pulse_at = Some(now);
            }
            AnimPhase::Visible | AnimPhase::Exiting => {
                win.set_opacity(1.0);
                win.show_all();
                win.move_(base_pos.0, base_pos.1);
                self.phase = AnimPhase::Visible;
                self.pulse_at = Some(now);
            }
        }
    }

    fn start_hide(&mut self) {
        if matches!(self.phase, AnimPhase::Hidden | AnimPhase::Exiting) {
            return;
        }
        self.phase = AnimPhase::Exiting;
        self.started_at = Instant::now();
        self.pulse_at = None;
    }

    fn tick(&mut self, win: &gtk::Window, now: Instant) {
        match self.phase {
            AnimPhase::Hidden => {}
            AnimPhase::Entering => {
                let t = (now.duration_since(self.started_at).as_secs_f32()
                    / (ENTER_MS as f32 / 1000.0))
                    .clamp(0.0, 1.0);
                let e = ease_out_quart(t);
                let dy =
                    (self.slide_sign as f64 * ENTER_SLIDE_PX * (1.0 - e as f64)).round() as i32;
                win.set_opacity(e as f64);
                win.move_(self.base_pos.0, self.base_pos.1 + dy);
                if t >= 1.0 {
                    win.set_opacity(1.0);
                    win.move_(self.base_pos.0, self.base_pos.1);
                    self.phase = AnimPhase::Visible;
                }
            }
            AnimPhase::Visible => {
                if let Some(pulse_at) = self.pulse_at {
                    let t = (now.duration_since(pulse_at).as_secs_f32()
                        / (PULSE_MS as f32 / 1000.0))
                        .clamp(0.0, 1.0);
                    let nudge = -(self.slide_sign as f64 * PULSE_NUDGE_PX * (PI * t as f64).sin())
                        .round() as i32;
                    win.move_(self.base_pos.0, self.base_pos.1 + nudge);
                    if t >= 1.0 {
                        win.move_(self.base_pos.0, self.base_pos.1);
                        self.pulse_at = None;
                    }
                }
            }
            AnimPhase::Exiting => {
                let t = (now.duration_since(self.started_at).as_secs_f32()
                    / (EXIT_MS as f32 / 1000.0))
                    .clamp(0.0, 1.0);
                let e = ease_in_cubic(t);
                let dy = (self.slide_sign as f64 * EXIT_SLIDE_PX * e as f64).round() as i32;
                win.set_opacity((1.0 - e) as f64);
                win.move_(self.base_pos.0, self.base_pos.1 + dy);
                if t >= 1.0 {
                    win.hide();
                    self.phase = AnimPhase::Hidden;
                }
            }
        }
    }
}

pub(crate) struct GtkHud {
    css: gtk::CssProvider,
    dark: Option<bool>,
    osd_win: Option<gtk::Window>,
    osd_anim: PopupAnim,
    osd_hide_at: Option<Instant>,
    osd_current: Option<OsdPayload>,
    cheat_win: Option<gtk::Window>,
    cheat_anim: PopupAnim,
    cheat_hide_at: Option<Instant>,
    cheat_pinned: bool,
    cheat_mode: u8,
    cheat_snapshot: Option<Arc<Snapshot>>,
    cheat_position: HudPosition,
    cheat_dark: bool,
    cheat_action: Rc<Cell<u8>>,
}

impl GtkHud {
    pub(crate) fn available() -> bool {
        crate::shell::init_gtk() && gdk::Display::default().is_some_and(|d| d.backend().is_x11())
    }

    pub(crate) fn new() -> Self {
        let css = gtk::CssProvider::new();
        if let Some(screen) = gdk::Screen::default() {
            gtk::StyleContext::add_provider_for_screen(
                &screen,
                &css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
        Self {
            css,
            dark: None,
            osd_win: None,
            osd_anim: PopupAnim::default(),
            osd_hide_at: None,
            osd_current: None,
            cheat_win: None,
            cheat_anim: PopupAnim::default(),
            cheat_hide_at: None,
            cheat_pinned: false,
            cheat_mode: 0,
            cheat_snapshot: None,
            cheat_position: HudPosition::BottomRight,
            cheat_dark: true,
            cheat_action: Rc::new(Cell::new(ACTION_NONE)),
        }
    }

    fn ensure_theme(&mut self, dark: bool) {
        if self.dark == Some(dark) {
            return;
        }
        let _ = self.css.load_from_data(css_for_theme(dark).as_bytes());
        self.dark = Some(dark);
    }

    pub(crate) fn dismiss_osd(&mut self) {
        self.osd_hide_at = None;
        self.osd_anim.start_hide();
    }

    pub(crate) fn dismiss_auto_cheat(&mut self) {
        if !self.cheat_pinned && self.is_cheat_visible() {
            self.cheat_hide_at = None;
            self.cheat_anim.start_hide();
        }
    }

    pub(crate) fn show_osd(&mut self, payload: &OsdPayload, settings: &HudSettings, dark: bool) {
        self.dismiss_auto_cheat();
        self.ensure_theme(dark);
        let prev = if self.osd_anim.phase != AnimPhase::Hidden {
            self.osd_current.as_ref()
        } else {
            None
        };
        let merged = merge_rapid_osd(prev, payload.clone());
        self.osd_current = Some(merged.clone());

        let win = self
            .osd_win
            .get_or_insert_with(|| create_popup_window(true));
        clear_children(win);

        let card = gtk::Box::new(gtk::Orientation::Horizontal, 9);
        card.style_context().add_class("octopad-osd-card");
        card.set_size_request(OSD_W, OSD_H);

        let icon_color = if merged.kind == HudKind::Error {
            err_rgba(dark)
        } else {
            ink_rgba(dark)
        };
        card.pack_start(
            &icon_widget(merged.icon, 18, icon_color, dark),
            false,
            false,
            0,
        );

        let detail = gtk::Label::new(Some(&merged.detail));
        detail.style_context().add_class("octopad-osd-detail");
        detail.set_xalign(0.0);
        detail.set_hexpand(true);
        detail.set_ellipsize(pango::EllipsizeMode::End);
        card.pack_start(&detail, true, true, 0);

        if let Some(hint) = format_osd_right_hint(merged.key_hint.as_deref(), merged.repeat) {
            let hint_lbl = gtk::Label::new(Some(&hint));
            hint_lbl.style_context().add_class("octopad-osd-hint");
            card.pack_end(&hint_lbl, false, false, 0);
        }

        win.add(&card);
        card.show_all();
        win.resize(OSD_W, OSD_H);
        let base_pos = compute_gtk_origin(
            primary_workarea(),
            (OSD_W, OSD_H),
            settings.position,
            MARGIN,
        );
        self.osd_anim
            .start_show(win, base_pos, slide_direction(settings.position));
        win.queue_draw();
        tracing::debug!(
            position = settings.position.as_str(),
            requested_x = base_pos.0,
            requested_y = base_pos.1,
            repeat = merged.repeat,
            "GTK OSD popup shown"
        );
        self.osd_hide_at =
            Some(Instant::now() + Duration::from_millis(settings.osd_duration_ms.into()));
        pump_gtk();
    }

    pub(crate) fn show_cheat_sheet(
        &mut self,
        snapshot: Arc<Snapshot>,
        mode_index: u8,
        pinned: bool,
        settings: &HudSettings,
        dark: bool,
    ) {
        self.dismiss_osd();
        self.cheat_snapshot = Some(snapshot);
        self.cheat_mode = mode_index;
        self.cheat_pinned = pinned;
        self.cheat_position = settings.position;
        self.cheat_dark = dark;
        self.cheat_hide_at = if pinned {
            None
        } else {
            Some(Instant::now() + Duration::from_millis(settings.cheat_sheet_duration_ms.into()))
        };
        self.render_cheat_sheet(true);
    }

    fn render_cheat_sheet(&mut self, animate_show: bool) {
        let Some(snapshot) = self.cheat_snapshot.clone() else {
            return;
        };
        let dark = self.cheat_dark;
        self.ensure_theme(dark);
        let win = self
            .cheat_win
            .get_or_insert_with(|| create_popup_window(false));
        clear_children(win);

        let panel = gtk::Box::new(gtk::Orientation::Vertical, 7);
        panel.style_context().add_class("octopad-cheat-panel");
        panel.set_size_request(CHEAT_W, CHEAT_H);

        // Minimal header: OctoPad logo mark + layer name | optional Host N + close X.
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        header.set_size_request(-1, 22);
        header.pack_start(
            &icon_widget(HudIcon::OctoPad, 16, ink_rgba(dark), dark),
            false,
            false,
            0,
        );

        let mode_label = if self.cheat_mode == 1 {
            "Home Assistant"
        } else {
            "Desktop"
        };
        let layer_btn = gtk::Button::with_label(mode_label);
        layer_btn.style_context().add_class("octopad-cheat-layer");
        layer_btn.set_relief(gtk::ReliefStyle::None);
        if self.cheat_pinned {
            let act = self.cheat_action.clone();
            layer_btn.connect_clicked(move |_| act.set(ACTION_FLIP_LAYER));
        } else {
            layer_btn.set_sensitive(false);
        }
        header.pack_start(&layer_btn, false, false, 0);

        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        header.pack_start(&spacer, true, true, 0);

        if self.cheat_pinned {
            let close_btn = gtk::Button::new();
            close_btn.add(&close_icon_widget(14, muted_rgba(dark)));
            close_btn.style_context().add_class("octopad-cheat-close");
            close_btn.set_relief(gtk::ReliefStyle::None);
            let act = self.cheat_action.clone();
            close_btn.connect_clicked(move |_| act.set(ACTION_CLOSE));
            header.pack_end(&close_btn, false, false, 0);
        }
        if let Some(host) = snapshot.device.active_host {
            let host_lbl = gtk::Label::new(Some(&format!("Host {host}")));
            host_lbl.style_context().add_class("octopad-cheat-host");
            header.pack_end(&host_lbl, false, false, 4);
        }
        panel.pack_start(&header, false, false, 0);

        // 2x4 tactile keycap grid
        let grid = gtk::Grid::new();
        grid.set_row_spacing(6);
        grid.set_column_spacing(6);
        grid.set_row_homogeneous(true);
        grid.set_column_homogeneous(true);

        for index in 0..8usize {
            let button = snapshot
                .config
                .button(self.cheat_mode as usize, index)
                .cloned()
                .unwrap_or_default();
            let tile_data = cheat_sheet_tile(&button, index);
            let highlighted = snapshot.last_press.is_some_and(|press| {
                press.mode.index() == self.cheat_mode as usize && press.index as usize == index
            });

            let tile = gtk::Box::new(gtk::Orientation::Vertical, 3);
            let class = if tile_data.empty {
                "octopad-tile-empty"
            } else if highlighted {
                "octopad-tile-lit"
            } else {
                "octopad-tile"
            };
            tile.style_context().add_class(class);
            tile.set_size_request(104, 72);

            let top = gtk::Box::new(gtk::Orientation::Horizontal, 4);
            if let Some(icon) = tile_data.icon {
                top.pack_start(
                    &icon_widget(icon, 15, ink_rgba(dark), dark),
                    false,
                    false,
                    0,
                );
            }
            let gap = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            gap.set_hexpand(true);
            top.pack_start(&gap, true, true, 0);

            let num_lbl = gtk::Label::new(Some(&format!("{}", index + 1)));
            num_lbl.style_context().add_class("octopad-tile-num");
            top.pack_end(&num_lbl, false, false, 0);
            tile.pack_start(&top, false, false, 0);

            if !tile_data.empty {
                let lbl = gtk::Label::new(Some(&tile_data.label));
                lbl.style_context().add_class("octopad-tile-label");
                lbl.set_xalign(0.0);
                lbl.set_ellipsize(pango::EllipsizeMode::End);
                tile.pack_start(&lbl, false, false, 0);

                if let Some(sec) = tile_data.secondary.as_deref() {
                    let sec_lbl = gtk::Label::new(Some(sec));
                    sec_lbl.style_context().add_class("octopad-tile-sec");
                    sec_lbl.set_xalign(0.0);
                    sec_lbl.set_ellipsize(pango::EllipsizeMode::End);
                    tile.pack_start(&sec_lbl, false, false, 0);
                }
            }

            grid.attach(&tile, (index % 4) as i32, (index / 4) as i32, 1, 1);
        }
        panel.pack_start(&grid, true, true, 0);

        win.add(&panel);
        win.resize(CHEAT_W, CHEAT_H);
        let base_pos = compute_gtk_origin(
            primary_workarea(),
            (CHEAT_W, CHEAT_H),
            self.cheat_position,
            MARGIN,
        );
        if animate_show {
            self.cheat_anim
                .start_show(win, base_pos, slide_direction(self.cheat_position));
            tracing::debug!(
                position = self.cheat_position.as_str(),
                pinned = self.cheat_pinned,
                requested_x = base_pos.0,
                requested_y = base_pos.1,
                "GTK cheat-sheet popup shown"
            );
        } else {
            win.show_all();
        }
        pump_gtk();
    }

    pub(crate) fn is_cheat_visible(&self) -> bool {
        !matches!(
            self.cheat_anim.phase,
            AnimPhase::Hidden | AnimPhase::Exiting
        ) && self.cheat_win.as_ref().is_some_and(|w| w.is_visible())
    }

    pub(crate) fn toggle_cheat_sheet(
        &mut self,
        snapshot: Arc<Snapshot>,
        settings: &HudSettings,
        dark: bool,
    ) {
        if self.is_cheat_visible() {
            self.cheat_hide_at = None;
            self.cheat_pinned = false;
            self.cheat_anim.start_hide();
            tracing::debug!("GTK cheat-sheet popup exiting");
            pump_gtk();
            return;
        }
        let mode = snapshot.mode_index;
        self.show_cheat_sheet(snapshot, mode, true, settings, dark);
    }

    pub(crate) fn sync_snapshot(&mut self, snapshot: Arc<Snapshot>, dark: bool) {
        if !self.is_cheat_visible() {
            return;
        }
        if !self.cheat_pinned {
            self.cheat_mode = snapshot
                .device
                .pad_mode
                .map(|m| m.index() as u8)
                .unwrap_or(snapshot.mode_index);
        }
        self.cheat_snapshot = Some(snapshot);
        self.cheat_dark = dark;
        self.render_cheat_sheet(false);
    }

    pub(crate) fn is_active(&self) -> bool {
        self.osd_win.is_some() || self.cheat_win.is_some()
    }

    pub(crate) fn poll(&mut self) {
        pump_gtk();
        match self.cheat_action.replace(ACTION_NONE) {
            ACTION_CLOSE => {
                self.cheat_pinned = false;
                self.cheat_hide_at = None;
                self.cheat_anim.start_hide();
            }
            ACTION_FLIP_LAYER => {
                self.cheat_mode = u8::from(self.cheat_mode == 0);
                self.render_cheat_sheet(false);
            }
            _ => {}
        }
        let now = Instant::now();
        if let Some(at) = self.osd_hide_at
            && now >= at
        {
            self.osd_hide_at = None;
            self.osd_anim.start_hide();
        }
        if let Some(at) = self.cheat_hide_at
            && now >= at
        {
            self.cheat_hide_at = None;
            if !self.cheat_pinned {
                self.cheat_anim.start_hide();
            }
        }
        if let Some(win) = self.osd_win.as_ref() {
            self.osd_anim.tick(win, now);
            if self.osd_anim.phase == AnimPhase::Hidden {
                self.osd_current = None;
            }
        }
        if let Some(win) = self.cheat_win.as_ref() {
            self.cheat_anim.tick(win, now);
        }
    }

    pub(crate) fn close_all(&mut self) {
        self.osd_hide_at = None;
        self.osd_current = None;
        self.cheat_hide_at = None;
        self.cheat_pinned = false;
        self.osd_anim.phase = AnimPhase::Hidden;
        self.cheat_anim.phase = AnimPhase::Hidden;
        if let Some(win) = self.osd_win.take() {
            win.close();
        }
        if let Some(win) = self.cheat_win.take() {
            win.close();
        }
        pump_gtk();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_gtk_origin_places_all_six_positions_and_clamps() {
        let wa = (800, 240, 1920, 1040);
        let sz = (OSD_W, OSD_H);
        assert_eq!(
            compute_gtk_origin(wa, sz, HudPosition::TopLeft, 16),
            (816, 256)
        );
        assert_eq!(
            compute_gtk_origin(wa, sz, HudPosition::TopCenter, 16),
            (1642, 256)
        );
        assert_eq!(
            compute_gtk_origin(wa, sz, HudPosition::TopRight, 16),
            (2468, 256)
        );
        assert_eq!(
            compute_gtk_origin(wa, sz, HudPosition::BottomLeft, 16),
            (816, 1220)
        );
        assert_eq!(
            compute_gtk_origin(wa, sz, HudPosition::BottomCenter, 16),
            (1642, 1220)
        );
        assert_eq!(
            compute_gtk_origin(wa, sz, HudPosition::BottomRight, 16),
            (2468, 1220)
        );

        let cheat = (CHEAT_W, CHEAT_H);
        assert_eq!(
            compute_gtk_origin(wa, cheat, HudPosition::BottomLeft, 16),
            (816, 1068)
        );

        let tiny = (10, 20, 100, 30);
        assert_eq!(
            compute_gtk_origin(tiny, sz, HudPosition::BottomRight, 16),
            (10, 20)
        );
    }
}
