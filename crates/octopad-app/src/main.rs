//! OctoPad for Windows, the Rust rewrite.
//!
//! The binary is deliberately thin: it starts the core and opens one GPUI
//! window. Everything a user can see comes from [`octopad_core::Snapshot`], and
//! everything the user can do is an [`octopad_core::Command`].

// Release builds on Windows are a GUI program: without this the installed app
// opens a console window beside the main window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod forms;
mod hud;
#[cfg(target_os = "linux")]
mod hud_gtk;
mod icons;
mod kinds;
mod pages;
mod shell;
mod theme;
mod tray;

use gpui_kit::component::TitleBar;
use gpui_kit::*;

/// How the window is opened, at startup and again from the tray.
fn window_options(bounds: WindowBounds) -> WindowOptions {
    WindowOptions {
        titlebar: Some(TitleBar::title_bar_options()),
        // The title bar handles its own dragging and double click.
        app_owns_titlebar_drag: true,
        // Request client-side decorations on Linux (Wayland/X11) so `WindowBorder`
        // draws the rounded frame and shadow; Windows ignores it and keeps native
        // DWM rounding and Snap Layouts.
        window_decorations: Some(WindowDecorations::Client),
        // Match `octopad.desktop` so Wayland (`xdg_toplevel.set_app_id`) and X11
        // (`WM_CLASS`) resolve the application icon in the dock and overview.
        app_id: Some("octopad".into()),
        window_bounds: Some(bounds),
        window_min_size: Some(size(px(940.), px(620.))),
        ..TitleBar::window_options()
    }
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .init();

    // A second launch wakes the first and ends here. OCTOPAD_INSTANCE lets a
    // development build run beside the installed app.
    let instance = format!(
        "{}{}",
        shell::single::NAME,
        std::env::var("OCTOPAD_INSTANCE").unwrap_or_default()
    );
    let request = if std::env::args().any(|arg| arg == "--cheat-sheet") {
        shell::single::WakeKind::ToggleCheatSheet
    } else {
        shell::single::WakeKind::Show
    };
    let shell::single::Role::First { guard, wake } = shell::single::acquire(&instance, request)
    else {
        return;
    };

    application().with_assets(icons::AppAssets).run(move |cx| {
        // Registers the theme, the component globals and the window
        // extensions; nothing styled renders before this call.
        init(cx);

        let bounds = Bounds::centered(None, size(px(1180.), px(780.)), cx);
        let options = window_options(WindowBounds::Windowed(bounds));

        open_window(options, cx, |window, cx| {
            cx.new(|cx| app::OctoPadApp::new(window, cx, wake))
        })
        .detach_and_log_err(cx);
    });
    drop(guard);
}
