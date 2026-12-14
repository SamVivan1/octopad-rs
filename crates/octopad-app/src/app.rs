//! The window: header, sidebar, page body, and the bridge to the core.
//!
//! Rendering is a pure function of `Snapshot`; the only mutable state kept
//! here is interface state (which page is open, sidebar collapsed, console
//! scrollback). All device and configuration logic lives in `octopad-core`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode, TitleBar, h_flex, v_flex};
use gpui_kit::*;
use octopad_core::{
    Command, Core, CoreOptions, Direction, Event, Level, Snapshot, Trigger, Update,
};

use crate::pages::{Page, muted_text};
use crate::theme::{Palette, palette};
use crate::tray::{Tray, TrayAction};

/// What a menu entry does when chosen.
type MenuAction = Box<dyn Fn(&mut OctoPadApp, &mut Context<OctoPadApp>)>;

/// What waits for the answer to "you have unsaved changes".
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pending {
    Quit,
    Reset,
    ApplyBuiltIn(String),
    ApplyUser(String),
    /// Always asks: deleting a preset cannot be undone.
    DeleteUser(String),
}

impl Pending {
    fn verb(&self) -> &'static str {
        match self {
            Self::Quit => "quitting",
            Self::Reset => "resetting",
            Self::ApplyBuiltIn(_) | Self::ApplyUser(_) => "applying a preset",
            Self::DeleteUser(_) => "deleting",
        }
    }
}

pub struct OctoPadApp {
    core: Core,
    pub(crate) snapshot: Arc<Snapshot>,
    pub(crate) page: Page,
    pub(crate) sidebar_collapsed: bool,
    pub(crate) console: Vec<(Direction, String)>,
    pub(crate) message: Option<(Level, String)>,
    /// The message the expiry timer is counting for, and since when.
    message_shown: Option<(Level, String)>,
    message_at: Option<Instant>,
    /// Settings: new device name (widget state; sent as `RenameDevice`).
    pub(crate) rename_input: Entity<InputState>,
    /// Profiles: name for "Save as preset" (widget state).
    pub(crate) preset_input: Entity<InputState>,
    /// Started with `--hidden`: go to the tray once the window exists.
    start_hidden: bool,
    /// The Menu dropdown (the Python window's Menu) is open.
    pub(crate) menu_open: bool,
    window_title: String,
    /// The inspector's label field. Widget state only: the text it holds is
    /// sent as `SetLabel` and re-read from the snapshot.
    pub(crate) label_input: Entity<InputState>,
    /// Which trigger tab the inspector shows (widget state).
    pub(crate) trigger_tab: Trigger,
    /// Which action row has its kind list open.
    pub(crate) kind_menu: Option<usize>,
    /// The launch-app picker's filter box.
    pub(crate) app_filter: Entity<InputState>,
    /// One text input per (trigger, row, field) of the open action forms.
    pub(crate) field_inputs: RefCell<HashMap<String, Entity<InputState>>>,
    pub(crate) field_subs: RefCell<Vec<Subscription>>,
    /// Console command box, its history (oldest first) and the recall cursor.
    pub(crate) command_input: Entity<InputState>,
    /// Settings: Home Assistant URL and token boxes (widget state; the token is
    /// sent once with `SetHaCredentials` and never read back).
    pub(crate) ha_url_input: Entity<InputState>,
    pub(crate) ha_token_input: Entity<InputState>,
    /// The entity picker's search box and the domain it is narrowed to.
    pub(crate) ha_filter: Entity<InputState>,
    pub(crate) ha_domain: Option<String>,
    pub(crate) history: Vec<String>,
    pub(crate) history_pos: Option<usize>,
    /// Stop following new lines so the log can be read.
    pub(crate) console_paused: bool,
    pub(crate) console_scroll: ScrollHandle,
    /// `None` when the system gave no tray icon; closing then really closes.
    tray: Option<Tray>,
    /// Set while the unsaved-changes prompt is open.
    pub(crate) asking: Option<Pending>,
    /// Waiting for a save to land before doing this.
    saving_for: Option<Pending>,
    /// A second launch asking this window to show itself.
    wake: std::sync::mpsc::Receiver<()>,
    /// Set before a real quit so the close handler lets the window go.
    quitting: Rc<Cell<bool>>,
    _subscriptions: Vec<Subscription>,
}

impl OctoPadApp {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        wake: std::sync::mpsc::Receiver<()>,
    ) -> Self {
        // Follow the Windows light/dark appearance instead of hard-coding one.
        let mode = match window.appearance() {
            WindowAppearance::Light | WindowAppearance::VibrantLight => ThemeMode::Light,
            _ => ThemeMode::Dark,
        };
        Theme::change(mode, None, cx);

        let core = Core::start(CoreOptions::default());
        let snapshot = core.snapshot();
        let updates = core.subscribe();

        // The core owns its own thread; the window polls the subscription and
        // repaints only when a new snapshot or event arrives.
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                while let Ok(update) = updates.try_recv() {
                    let alive = this
                        .update(cx, |app, cx| {
                            app.apply(update, cx);
                        })
                        .is_ok();
                    if !alive {
                        return;
                    }
                }
                let alive = this
                    .update_in(cx, |app, window, cx| app.poll_tray(window, cx))
                    .is_ok();
                if !alive {
                    return;
                }
            }
        })
        .detach();

        let tray = Tray::new(&snapshot);
        let quitting = Rc::new(Cell::new(false));
        {
            let quitting = quitting.clone();
            let has_tray = tray.is_some();
            window.on_window_should_close(cx, move |window, _| {
                if quitting.get() || !has_tray {
                    return true;
                }
                crate::shell::set_visible(window, false);
                false
            });
        }

        let label_input = cx.new(|cx| InputState::new(window, cx).placeholder("Button label"));
        let app_filter =
            cx.new(|cx| InputState::new(window, cx).placeholder("Filter applications"));
        let command_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Send a command, e.g. WHO"));
        let rename_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("New name (1-24 characters)"));
        let preset_input = cx.new(|cx| InputState::new(window, cx).placeholder("Preset name"));
        let ha_url_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("http://homeassistant.local:8123"));
        if let Some(url) = snapshot.ha.url.clone() {
            ha_url_input.update(cx, |input, cx| input.set_value(url, window, cx));
        }
        let ha_token_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(if snapshot.ha.configured {
                "Token saved: type a new one to replace it"
            } else {
                "Long-lived access token"
            })
        });
        ha_token_input.update(cx, |input, cx| input.set_masked(true, window, cx));
        let ha_filter = cx.new(|cx| InputState::new(window, cx).placeholder("Search entities"));
        let subscriptions = vec![
            cx.subscribe(&ha_filter, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe_in(
                &command_input,
                window,
                |app, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        app.submit_command(window, cx);
                    }
                },
            ),
            cx.subscribe(&app_filter, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe(&label_input, |app, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    app.send(Command::SetLabel { text });
                }
            }),
        ];

        Self {
            core,
            snapshot,
            page: Page::Buttons,
            sidebar_collapsed: false,
            console: Vec::new(),
            message: None,
            message_shown: None,
            message_at: None,
            rename_input,
            preset_input,
            menu_open: false,
            start_hidden: std::env::args().any(|arg| arg == "--hidden"),
            window_title: String::new(),
            label_input,
            trigger_tab: Trigger::Single,
            kind_menu: None,
            app_filter,
            field_inputs: RefCell::new(HashMap::new()),
            field_subs: RefCell::new(Vec::new()),
            command_input,
            ha_url_input,
            ha_token_input,
            ha_filter,
            ha_domain: None,
            history: Vec::new(),
            history_pos: None,
            console_paused: false,
            console_scroll: ScrollHandle::new(),
            tray,
            asking: None,
            saving_for: None,
            wake,
            quitting,
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn send(&self, command: Command) {
        self.core.send(command);
    }

    pub(crate) fn palette(&self, cx: &Context<Self>) -> Palette {
        palette(cx.theme().mode)
    }

    /// Native open dialog (GPUI's own, see ADR 0006). The core reads and
    /// validates the file; cancelling does nothing, a dialog failure is shown.
    pub(crate) fn pick_profile_to_import(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import profile".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = picked.await;
            this.update(cx, |app, cx| {
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            app.send(Command::ImportProfileFile { path });
                        }
                    }
                    Ok(Ok(None)) | Err(_) => {}
                    Ok(Err(error)) => {
                        app.message = Some((
                            Level::Error,
                            format!("Could not open the file dialog: {error}"),
                        ));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Do `pending`, but ask first when there is something unsaved.
    pub(crate) fn request(&mut self, pending: Pending, cx: &mut Context<Self>) {
        if self.snapshot.dirty || matches!(pending, Pending::DeleteUser(_)) {
            self.asking = Some(pending);
            cx.notify();
        } else {
            self.run(pending, cx);
        }
    }

    fn run(&mut self, pending: Pending, cx: &mut Context<Self>) {
        self.asking = None;
        match pending {
            Pending::Quit => {
                self.quitting.set(true);
                cx.quit();
            }
            Pending::Reset => self.send(Command::ResetToDefault),
            Pending::ApplyBuiltIn(id) => self.send(Command::ApplyBuiltInPreset { id }),
            Pending::ApplyUser(name) => self.send(Command::ApplyUserPreset { name }),
            Pending::DeleteUser(name) => self.send(Command::DeleteUserPreset { name }),
        }
        cx.notify();
    }

    fn answer(&mut self, save: Option<bool>, cx: &mut Context<Self>) {
        let Some(pending) = self.asking.take() else {
            return;
        };
        match save {
            // Cancel
            None => {}
            Some(true) if matches!(pending, Pending::DeleteUser(_)) => self.run(pending, cx),
            Some(true) => {
                self.saving_for = Some(pending);
                self.send(Command::Save);
            }
            Some(false) => self.run(pending, cx),
        }
        cx.notify();
    }

    fn prompt(&self, pending: Pending, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let is_delete = matches!(pending, Pending::DeleteUser(_));
        let button = |id: &'static str, label: &'static str, primary: bool| {
            div()
                .id(id)
                .h(px(32.))
                .px_4()
                .flex()
                .items_center()
                .rounded_lg()
                .bg(if primary { p.accent() } else { p.card() })
                .text_color(if primary {
                    p.color(p.accent_fg)
                } else {
                    p.text()
                })
                .border_1()
                .border_color(p.border())
                .child(label)
        };
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui_kit::black().opacity(0.45))
            .child(
                v_flex()
                    .w(px(420.))
                    .p_4()
                    .gap_3()
                    .rounded_lg()
                    .bg(p.panel())
                    .border_1()
                    .border_color(p.border())
                    .child(div().text_lg().child(match &pending {
                        Pending::DeleteUser(_) => "Delete preset",
                        _ => "Unsaved changes",
                    }))
                    .child(muted_text(
                        &p,
                        match &pending {
                            Pending::DeleteUser(name) => {
                                format!("Delete the preset '{name}'? This cannot be undone.")
                            }
                            _ => format!(
                                "The profile has changes that are not saved. Save them before {}?",
                                pending.verb()
                            ),
                        },
                    ))
                    .child(
                        h_flex()
                            .gap_2()
                            .justify_end()
                            .child(
                                button("ask-cancel", "Cancel", false)
                                    .on_click(cx.listener(|app, _, _, cx| app.answer(None, cx))),
                            )
                            .child(
                                button(
                                    "ask-discard",
                                    if is_delete { "Delete" } else { "Don't save" },
                                    is_delete,
                                )
                                .on_click(cx.listener(|app, _, _, cx| app.answer(Some(false), cx))),
                            )
                            .when(!is_delete, |this| {
                                this.child(button("ask-save", "Save", true).on_click(
                                    cx.listener(|app, _, _, cx| app.answer(Some(true), cx)),
                                ))
                            }),
                    ),
            )
    }

    /// Run what was clicked in the tray menu.
    fn poll_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // `--hidden`: start in the tray, unless there is no tray to find it in.
        if std::mem::take(&mut self.start_hidden) && self.tray.is_some() {
            crate::shell::set_visible(window, false);
        }
        // The title follows the pad mode, as in the Python window.
        let title = if self.snapshot.mode_index == 1 {
            "OctoPad - Home Assistant Mode"
        } else {
            "OctoPad - Desktop Mode"
        };
        if self.window_title != title {
            self.window_title = title.to_string();
            window.set_window_title(title);
        }
        // A message stays 4 s, an error 6 s (the Python status bar).
        if self.message != self.message_shown {
            self.message_shown = self.message.clone();
            self.message_at = self.message.as_ref().map(|_| Instant::now());
        }
        if let (Some(at), Some((level, _))) = (self.message_at, self.message.as_ref()) {
            let limit = if *level == Level::Error { 6 } else { 4 };
            if at.elapsed() >= Duration::from_secs(limit) {
                self.message = None;
                self.message_shown = None;
                self.message_at = None;
                cx.notify();
            }
        }
        let mut actions = Vec::new();
        while self.wake.try_recv().is_ok() {
            actions.push(TrayAction::Show);
        }
        if let Some(tray) = self.tray.as_ref() {
            actions.extend(tray.poll());
        }
        for action in actions {
            match action {
                TrayAction::Show => {
                    crate::shell::set_visible(window, true);
                    window.activate_window();
                }
                TrayAction::Quit => {
                    crate::shell::set_visible(window, true);
                    window.activate_window();
                    self.request(Pending::Quit, cx);
                }
                TrayAction::Send(command) => self.send(command),
            }
        }
    }

    /// Send the console box's line to the pad and remember it.
    fn submit_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let line = self.command_input.read(cx).value().trim().to_string();
        if line.is_empty() {
            return;
        }
        if self.history.last() != Some(&line) {
            self.history.push(line.clone());
        }
        self.history_pos = None;
        self.send(Command::SendCommand { line });
        self.command_input
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    /// Up/Down in the command box walks the history.
    pub(crate) fn recall_history(&mut self, up: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.history.is_empty() {
            return;
        }
        let last = self.history.len() - 1;
        let next = match (self.history_pos, up) {
            (None, true) => Some(last),
            (None, false) => return,
            (Some(0), true) => Some(0),
            (Some(i), true) => Some(i - 1),
            (Some(i), false) if i >= last => None,
            (Some(i), false) => Some(i + 1),
        };
        self.history_pos = next;
        let text = next.map(|i| self.history[i].clone()).unwrap_or_default();
        self.command_input
            .update(cx, |input, cx| input.set_value(text, window, cx));
    }

    /// Native save dialog; the core writes the file.
    pub(crate) fn pick_profile_to_export(&mut self, cx: &mut Context<Self>) {
        let directory = std::env::current_dir().unwrap_or_default();
        let picked = cx.prompt_for_new_path(&directory, Some("octopad-profile.json"));
        cx.spawn(async move |this, cx| {
            let result = picked.await;
            this.update(cx, |app, cx| {
                match result {
                    Ok(Ok(Some(path))) => app.send(Command::ExportProfileFile { path }),
                    Ok(Ok(None)) | Err(_) => {}
                    Ok(Err(error)) => {
                        app.message = Some((
                            Level::Error,
                            format!("Could not open the file dialog: {error}"),
                        ));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn apply(&mut self, update: Update, cx: &mut Context<Self>) {
        match update {
            Update::Snapshot(snapshot) => {
                if let Some(tray) = self.tray.as_mut() {
                    tray.sync(&snapshot);
                }
                self.snapshot = snapshot;
                if !self.snapshot.dirty
                    && let Some(pending) = self.saving_for.take()
                {
                    self.run(pending, cx);
                }
            }
            Update::Event(event) => match event {
                Event::Console { direction, line } => {
                    self.console.push((direction, line));
                    if self.console.len() > 500 {
                        self.console.remove(0);
                    }
                }
                Event::Toast { level, message } => {
                    self.message = Some((level, message));
                }
                Event::Failed { message } => {
                    // The save failed: stay where we are instead of quitting.
                    self.saving_for = None;
                    self.message = Some((Level::Error, message));
                }
                Event::Unsupported { command } => {
                    self.message = Some((
                        Level::Warning,
                        format!("Not available in this build yet: {command}"),
                    ));
                }
                Event::ProfileExported { text } => {
                    // There is no file picker yet; show the profile in the
                    // console so the data is not lost.
                    self.console.push((Direction::Info, text));
                }
                // Running the press is the action engine's job (M2).
                Event::ButtonPressed { .. } => {}
                Event::Quit => {
                    self.request(Pending::Quit, cx);
                }
            },
        }
        cx.notify();
    }

    fn title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        TitleBar::new().child(
            h_flex()
                .w_full()
                .h(px(54.))
                .px_3()
                .gap_3()
                .items_center()
                .bg(p.panel())
                .border_b_1()
                .border_color(p.border())
                .child(self.menu_button(cx))
                .child(self.file_menu_button(cx))
                .child(
                    h_flex()
                        .gap_2()
                        .items_baseline()
                        .child(div().text_base().text_color(p.text()).child("OctoPad"))
                        .child(
                            div().text_xs().text_color(p.muted()).child(
                                self.snapshot
                                    .config
                                    .mode(self.snapshot.mode_index as usize)
                                    .map(|mode| mode.name.clone())
                                    .unwrap_or_default(),
                            ),
                        ),
                )
                .child(div().flex_1())
                .child(self.pills(cx))
                .child(self.save_button(cx)),
        )
    }

    fn menu_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let collapsed = self.sidebar_collapsed;
        div()
            .id("menu")
            // Inside the title bar a plain child is part of the drag area and the
            // system swallows the click; occluding makes it an ordinary button.
            .occlude()
            .w(px(32.))
            .h(px(32.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_lg()
            .bg(p.card())
            .border_1()
            .border_color(p.border())
            .text_color(p.muted())
            .child("☰")
            .on_click(cx.listener(move |app, _, _, cx| {
                app.sidebar_collapsed = !collapsed;
                cx.notify();
            }))
    }

    fn file_menu_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        div()
            .id("file-menu")
            // Inside the title bar a plain child is part of the drag area and the
            // system swallows the click; occluding makes it an ordinary button.
            .occlude()
            .h(px(32.))
            .px_3()
            .flex()
            .items_center()
            .rounded_lg()
            .bg(if self.menu_open { p.accent() } else { p.card() })
            .text_color(if self.menu_open {
                p.color(p.accent_fg)
            } else {
                p.text()
            })
            .border_1()
            .border_color(p.border())
            .text_sm()
            .child("Menu")
            .on_click(cx.listener(|app, _, _, cx| {
                app.menu_open = !app.menu_open;
                cx.notify();
            }))
    }

    /// The Python window's Menu: Save, Save as preset, Profiles, Built-in
    /// presets, About. Every entry does what its page button does.
    fn menu_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let entry = |id: String, label: String, on_click: MenuAction| {
            div()
                .id(id)
                .h(px(30.))
                .px_3()
                .flex()
                .items_center()
                .rounded_md()
                .text_sm()
                .text_color(p.text())
                .hover(|style| style.bg(p.card()))
                .child(label)
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.menu_open = false;
                    on_click(app, cx);
                    cx.notify();
                }))
        };
        let heading = |text: &'static str| {
            div()
                .px_3()
                .pt_2()
                .text_xs()
                .text_color(p.muted())
                .child(text)
        };
        let mut panel = v_flex()
            .absolute()
            .top(px(58.))
            .left(px(12.))
            .w(px(260.))
            .p_1()
            .gap_0()
            .rounded_lg()
            .bg(p.panel())
            .border_1()
            .border_color(p.border())
            .occlude()
            .child(entry(
                "menu-save".into(),
                "Save".into(),
                Box::new(|app, _| app.send(Command::Save)),
            ))
            .child(entry(
                "menu-save-preset".into(),
                "Save as Preset…".into(),
                Box::new(|app, _| app.page = Page::Profiles),
            ))
            .child(heading("Profiles"))
            .child(entry(
                "menu-import".into(),
                "Import Profile…".into(),
                Box::new(|app, cx| app.pick_profile_to_import(cx)),
            ))
            .child(entry(
                "menu-export".into(),
                "Export Profile…".into(),
                Box::new(|app, cx| app.pick_profile_to_export(cx)),
            ))
            .child(heading("Built-in Presets"));
        for (id, name, _) in octopad_core::config::BUILT_IN_PRESETS.iter() {
            let id = id.to_string();
            panel = panel.child(entry(
                format!("menu-preset-{id}"),
                name.to_string(),
                Box::new(move |app, cx| app.request(Pending::ApplyBuiltIn(id.clone()), cx)),
            ));
        }
        panel
            .child(div().h(px(1.)).my_1().bg(p.border()))
            .child(entry(
                "menu-about".into(),
                "About OctoPad".into(),
                Box::new(|app, _| app.page = Page::Settings),
            ))
    }

    fn save_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let dirty = self.snapshot.dirty;
        let label = if dirty { "Save •" } else { "Save" };
        div()
            .id("save")
            // Inside the title bar a plain child is part of the drag area and the
            // system swallows the click; occluding makes it an ordinary button.
            .occlude()
            .h(px(32.))
            .px_4()
            .flex()
            .items_center()
            .rounded_lg()
            .bg(if dirty { p.accent() } else { p.card() })
            .text_color(if dirty {
                p.color(p.accent_fg)
            } else {
                p.muted()
            })
            .border_1()
            .border_color(p.border())
            .child(label)
            .on_click(cx.listener(|app, _, _, cx| {
                app.send(Command::Save);
                cx.notify();
            }))
    }

    fn pills(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let snapshot = &self.snapshot;
        let usb = snapshot.serial.connected;
        let ble = snapshot.ble.connected;
        let policy = snapshot.links.policy;

        h_flex()
            .gap_2()
            .items_center()
            .child(pill(
                &p,
                if usb { p.ok } else { p.muted },
                &format!("USB {}", if usb { "Connected" } else { "Off" }),
            ))
            .child(pill(
                &p,
                if ble { p.ok } else { p.muted },
                &format!("BT {}", if ble { "Connected" } else { "Off" }),
            ))
            .child({
                let (health, text) = crate::tray::ha_label(&snapshot.ha);
                let colour = match health {
                    crate::tray::HaHealth::Connected => p.ok,
                    crate::tray::HaHealth::Checking => p.warn,
                    crate::tray::HaHealth::Disconnected => p.err,
                    crate::tray::HaHealth::NotConfigured => p.muted,
                };
                pill(&p, colour, text)
            })
            .child(pill(
                &p,
                if policy == octopad_core::InputLinkPolicy::Auto {
                    p.muted
                } else {
                    p.accent
                },
                &format!("Input: {}", title_case(policy.as_str())),
            ))
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let collapsed = self.sidebar_collapsed;
        let width = if collapsed { 56. } else { 200. };

        v_flex()
            .w(px(width))
            .h_full()
            .py_2()
            .gap_1()
            .bg(p.panel())
            .border_r_1()
            .border_color(p.border())
            .child(self.nav_item(Page::Buttons, "⌨", "Buttons", cx))
            .child(self.nav_item(Page::Console, "▤", "Console", cx))
            .child(self.nav_item(Page::Profiles, "🗂", "Profiles", cx))
            .child(self.nav_item(Page::Settings, "⚙", "Settings", cx))
            .child(self.nav_item(Page::Updates, "⬇", "Updates", cx))
            .child(div().flex_1())
            .child(
                div()
                    .px_3()
                    .text_xs()
                    .text_color(p.muted())
                    .child(if collapsed {
                        String::new()
                    } else {
                        format!(
                            "v{}  •  core {}",
                            self.snapshot.app_version,
                            octopad_core::API_VERSION
                        )
                    }),
            )
    }

    fn nav_item(
        &self,
        page: Page,
        glyph: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.palette(cx);
        let active = self.page == page;
        let collapsed = self.sidebar_collapsed;
        div()
            .id(format!("nav-{}", page as usize))
            .mx_2()
            .h(px(34.))
            .px_3()
            .flex()
            .items_center()
            .gap_3()
            .rounded_lg()
            .bg(if active {
                p.color(p.card_active)
            } else {
                p.panel()
            })
            .border_1()
            .border_color(if active { p.accent() } else { p.panel() })
            .text_color(if active { p.accent() } else { p.muted() })
            .child(glyph)
            .when(!collapsed, |this| this.child(label))
            .on_click(cx.listener(move |app, _, _, cx| {
                app.page = page;
                cx.notify();
            }))
    }

    fn message_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let (level, message) = self.message.clone().unwrap_or((Level::Info, String::new()));
        let colour = match level {
            Level::Success => p.ok,
            Level::Warning => p.warn,
            Level::Error => p.err,
            Level::Info => p.accent,
        };
        div()
            .w_full()
            .px_4()
            .py_2()
            .bg(p.color(colour))
            .text_color(p.color(0xffffff))
            .text_sm()
            .child(message)
    }
}

/// A tiny fluent conditional, since GPUI 0.3 no longer exports its own.
pub(crate) trait WhenExt: Sized {
    fn when(self, condition: bool, then: impl FnOnce(Self) -> Self) -> Self {
        if condition { then(self) } else { self }
    }
}

impl<T: Sized> WhenExt for T {}

pub(crate) fn pill(p: &Palette, colour: u32, label: &str) -> impl IntoElement {
    h_flex()
        .gap_2()
        .items_center()
        .h(px(26.))
        .px_3()
        .rounded_full()
        .bg(p.card())
        .border_1()
        .border_color(p.border())
        .text_xs()
        .text_color(p.text())
        .child(div().w(px(8.)).h(px(8.)).rounded_full().bg(p.color(colour)))
        .child(label.to_string())
}

pub(crate) fn title_case(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

impl Render for OctoPadApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let page = self.page;
        v_flex()
            .size_full()
            .bg(p.bg())
            .text_color(p.text())
            .on_key_down(cx.listener(|app, event: &KeyDownEvent, _, _| {
                let keys = &event.keystroke;
                if keys.key == "s" && keys.modifiers.control && app.snapshot.dirty {
                    app.send(Command::Save);
                }
            }))
            .child(self.title_bar(cx))
            .child(h_flex().flex_1().min_h_0().child(self.sidebar(cx)).child(
                v_flex().flex_1().min_w_0().h_full().child(match page {
                    Page::Buttons => self.page_buttons(window, cx).into_any_element(),
                    Page::Console => self.page_console(window, cx).into_any_element(),
                    Page::Profiles => self.page_profiles(window, cx).into_any_element(),
                    Page::Settings => self.page_settings(window, cx).into_any_element(),
                    Page::Updates => self.page_updates(window, cx).into_any_element(),
                }),
            ))
            .when(self.menu_open, |this| {
                this.child(
                    div()
                        .id("menu-backdrop")
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.menu_open = false;
                            cx.notify();
                        })),
                )
                .child(self.menu_panel(cx))
            })
            .when(self.message.is_some(), |this| {
                this.child(self.message_bar(cx))
            })
            .when(self.asking.is_some(), |this| {
                this.child(self.prompt(self.asking.clone().unwrap_or(Pending::Quit), cx))
            })
    }
}
