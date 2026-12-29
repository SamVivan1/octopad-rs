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

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::component::sidebar::{Sidebar, SidebarFooter, SidebarMenu, SidebarMenuItem};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
    window_corner_radii,
};
use gpui_kit::*;
use octopad_core::{
    Command, Core, CoreOptions, Direction, Event, HudKind, Level, Snapshot, ThemePref, Trigger,
    Update,
};

use crate::hud::{HudIcon, HudManager, OsdPayload, resolve_osd_icon};
use crate::pages::{IntegrationsTab, Page, SettingsTab};
use crate::shell::single::WakeKind;
use crate::theme::{Palette, palette};
use crate::tray::{Tray, TrayAction};

/// How long a key stays lit after the pad's key went down.
const FLASH_FOR: Duration = Duration::from_millis(180);

/// A key the pad just pressed. Presentation only: the press itself is
/// `snapshot.last_press`; this remembers when we first saw it.
struct PressFlash {
    mode: u8,
    index: u8,
    at: Instant,
}

/// What waits for the answer to "you have unsaved changes".
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pending {
    Quit,
    Reset,
    /// Opens the file dialog once the question is answered.
    Import,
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
            Self::Import => "importing a profile",
            Self::ApplyBuiltIn(_) | Self::ApplyUser(_) => "applying a preset",
            Self::DeleteUser(_) => "deleting",
        }
    }
}

/// What a click on one of the title bar lights does.
type LightAction = Rc<dyn Fn(&mut Window, &mut App)>;

/// What outlives a window that was closed to the tray.
struct Closed {
    /// Where the next window opens.
    bounds: WindowBounds,
    /// Keeps the app alive while no window owns it.
    _app: Entity<OctoPadApp>,
}

/// The parts that belong to one window. Built again when the window was closed
/// to the tray and a new one opens.
struct Widgets {
    label_input: Entity<InputState>,
    app_filter: Entity<InputState>,
    kind_filter: Entity<InputState>,
    command_input: Entity<InputState>,
    rename_input: Entity<InputState>,
    preset_input: Entity<InputState>,
    ha_url_input: Entity<InputState>,
    ha_token_input: Entity<InputState>,
    ha_filter: Entity<InputState>,
    subscriptions: Vec<Subscription>,
}

impl Widgets {
    fn new(snapshot: &Snapshot, window: &mut Window, cx: &mut Context<OctoPadApp>) -> Self {
        let appearance = cx.observe_window_appearance(window, |app, _, cx| {
            if app.snapshot.theme == ThemePref::System {
                crate::theme::apply(ThemePref::System, cx);
                cx.notify();
            }
        });
        // Someone who left the window wants their keys to work again.
        let activation = cx.observe_window_activation(window, |app, window, _| {
            if !window.is_window_active() {
                app.stop_picking();
            }
        });
        let label_input = cx.new(|cx| InputState::new(window, cx).placeholder("Button label"));
        let app_filter =
            cx.new(|cx| InputState::new(window, cx).placeholder("Filter applications"));
        let kind_filter =
            cx.new(|cx| InputState::new(window, cx).placeholder("What should this do?"));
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
            appearance,
            activation,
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
            cx.subscribe_in(
                &kind_filter,
                window,
                |app, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => app.choose_first_kind(window, cx),
                    _ => {}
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
            label_input,
            app_filter,
            kind_filter,
            command_input,
            rename_input,
            preset_input,
            ha_url_input,
            ha_token_input,
            ha_filter,
            subscriptions,
        }
    }
}

pub struct OctoPadApp {
    core: Core,
    pub(crate) snapshot: Arc<Snapshot>,
    /// The latest pad press this window has already lit.
    seen_press: u64,
    flash: Option<PressFlash>,
    pub(crate) page: Page,
    pub(crate) settings_tab: SettingsTab,
    pub(crate) integrations_tab: IntegrationsTab,
    pub(crate) show_features: bool,
    pub(crate) sidebar_collapsed: bool,
    pub(crate) console: Vec<(Direction, String)>,
    pub(crate) message: Option<(Level, String)>,
    /// Settings: new device name (widget state; sent as `RenameDevice`).
    pub(crate) rename_input: Entity<InputState>,
    /// Profiles: name for "Save as preset" (widget state).
    pub(crate) preset_input: Entity<InputState>,
    /// Started with `--hidden`: go to the tray once the window exists.
    start_hidden: bool,
    window_title: String,
    /// The inspector's label field. Widget state only: the text it holds is
    /// sent as `SetLabel` and re-read from the snapshot.
    pub(crate) label_input: Entity<InputState>,
    /// Which trigger tab the inspector shows (widget state).
    pub(crate) trigger_tab: Trigger,
    /// The launch-app picker's filter box.
    pub(crate) app_filter: Entity<InputState>,
    /// The search box of the "what should this do" list.
    pub(crate) kind_filter: Entity<InputState>,
    /// The action whose kind is being chosen, and the one whose form is open.
    pub(crate) picking: Option<(Trigger, usize)>,
    pub(crate) open_row: Option<(Trigger, usize)>,
    /// The open form also shows its hand-typed fields.
    pub(crate) advanced: bool,
    /// The layer, button and trigger the inspector was last set up for.
    shown: Option<(u8, u8, Trigger)>,
    /// A key's menu was opened and the mouse has not come back to a key since.
    pub(crate) key_menu_open: bool,
    /// The key copied with "Copy key", as it was then.
    pub(crate) copied: Option<octopad_core::config::Button>,
    /// The trigger to show once this button is the selected one.
    pub(crate) wanted: Option<(u8, Trigger)>,
    /// Holds the keyboard while no field does, so the window's keys work.
    pub(crate) focus: FocusHandle,
    /// One text input per (trigger, row, field) of the open action forms.
    pub(crate) field_inputs: RefCell<HashMap<String, Entity<InputState>>>,
    /// One multi-line input per (trigger, row, field) of the open action forms.
    pub(crate) field_textareas: RefCell<HashMap<String, Entity<TextareaState>>>,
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
    /// The brand mark shown in the title bar.
    logo: Arc<Image>,
    /// The shortcut action waiting for a key combination.
    pub(crate) recording: Option<crate::forms::Recording>,
    /// Set while the unsaved-changes prompt is open.
    pub(crate) asking: Option<Pending>,
    /// The prompt's dialog has been put on screen for `asking`.
    prompt_shown: bool,
    /// Waiting for a save to land before doing this.
    saving_for: Option<Pending>,
    /// A second launch asking this window to show itself or toggle the cheat sheet.
    wake: std::sync::mpsc::Receiver<WakeKind>,
    pending_tray: Vec<TrayAction>,
    /// Transient OSD pill and quick 2x4 cheat-sheet overlay windows.
    pub(crate) hud: HudManager,
    /// Set before a real quit so the close handler lets the window go.
    quitting: Rc<Cell<bool>>,
    /// The open window; `None` while closed to the tray.
    window: Option<AnyWindowHandle>,
    closed: Option<Closed>,
    /// A new window was asked for and is not there yet.
    opening: bool,
    /// Left button went down on empty title bar space; next move drags (Linux CSD).
    titlebar_drag: bool,
    _subscriptions: Vec<Subscription>,
}

impl OctoPadApp {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        wake: std::sync::mpsc::Receiver<WakeKind>,
    ) -> Self {
        let hardware = std::env::var_os("OCTOPAD_NO_HARDWARE").is_none();
        let core = Core::start(CoreOptions {
            hardware,
            ..CoreOptions::default()
        });
        let snapshot = core.snapshot();
        // Subscribe BEFORE sending SelectButton so the updated snapshot is
        // guaranteed to reach the UI and auto-expand B2 on startup.
        let updates = core.subscribe();
        if snapshot.selected_button == 0 {
            core.send(Command::SelectButton { index: 1 });
        }
        // The saved Dark / Light / System choice; System follows OS appearance live.
        crate::theme::apply(snapshot.theme, cx);

        // Adaptive event-driven loop: 16 ms while HUD/updates are active,
        // 50 ms when idle with window open, 150 ms when hidden to the tray.
        // Only touches `window.update(...)` when real work is queued so GPU/CPU
        // stay near zero while idle.
        cx.spawn(async move |this, cx| {
            let mut next_delay = Duration::from_millis(50);
            loop {
                cx.background_executor().timer(next_delay).await;
                let mut had_update = false;
                while let Ok(update) = updates.try_recv() {
                    had_update = true;
                    let alive = this
                        .update(cx, |app, cx| {
                            app.apply(update, cx);
                        })
                        .is_ok();
                    if !alive {
                        return;
                    }
                }
                let Ok((window, needs_window_poll, hud_active)) = this.update(cx, |app, cx| {
                    app.hud.poll();
                    if app.window.is_none() {
                        app.poll_closed(cx);
                    }
                    let expected_title = if app.snapshot.mode_index == 1 {
                        "OctoPad - Home Assistant Mode"
                    } else {
                        "OctoPad - Desktop Mode"
                    };
                    let pending_actions = app.tray_actions();
                    let needs = app.start_hidden
                        || app.message.is_some()
                        || (app.asking.is_some() && !app.prompt_shown)
                        || app.window_title != expected_title
                        || !pending_actions.is_empty();
                    if needs {
                        app.pending_tray.extend(pending_actions);
                    }
                    (app.window, needs, app.hud.is_active())
                }) else {
                    return;
                };
                if needs_window_poll && let Some(window) = window {
                    let _ = window.update(cx, |_, window, cx| {
                        this.update(cx, |app, cx| app.poll_tray(window, cx))
                    });
                }
                next_delay = if hud_active || had_update {
                    Duration::from_millis(16)
                } else if window.is_some() {
                    Duration::from_millis(50)
                } else {
                    Duration::from_millis(150)
                };
            }
        })
        .detach();

        let tray = Tray::new(&snapshot);
        let mut widgets = Widgets::new(&snapshot, window, cx);
        widgets
            .subscriptions
            .push(cx.observe_window_appearance(window, |app, _window, cx| {
                if app.snapshot.theme == ThemePref::System {
                    crate::theme::apply(ThemePref::System, cx);
                    cx.notify();
                }
            }));

        let app = Self {
            core,
            seen_press: snapshot.last_press.map_or(0, |press| press.seq),
            flash: None,
            snapshot,
            page: Page::Buttons,
            settings_tab: SettingsTab::General,
            integrations_tab: IntegrationsTab::Monitor,
            show_features: true,
            sidebar_collapsed: false,
            console: Vec::new(),
            message: None,
            rename_input: widgets.rename_input,
            preset_input: widgets.preset_input,
            start_hidden: std::env::args().any(|arg| arg == "--hidden"),
            window_title: String::new(),
            label_input: widgets.label_input,
            trigger_tab: Trigger::Single,
            app_filter: widgets.app_filter,
            kind_filter: widgets.kind_filter,
            picking: None,
            open_row: None,
            advanced: false,
            shown: None,
            key_menu_open: false,
            copied: None,
            wanted: None,
            focus: cx.focus_handle(),
            field_inputs: RefCell::new(HashMap::new()),
            field_textareas: RefCell::new(HashMap::new()),
            field_subs: RefCell::new(Vec::new()),
            command_input: widgets.command_input,
            ha_url_input: widgets.ha_url_input,
            ha_token_input: widgets.ha_token_input,
            ha_filter: widgets.ha_filter,
            ha_domain: None,
            history: Vec::new(),
            history_pos: None,
            console_paused: false,
            console_scroll: ScrollHandle::new(),
            tray,
            logo: Arc::new(Image::from_bytes(
                ImageFormat::Png,
                include_bytes!("../assets/octopad-128.png").to_vec(),
            )),
            recording: None,
            asking: None,
            prompt_shown: false,
            saving_for: None,
            wake,
            pending_tray: Vec::new(),
            hud: HudManager::default(),
            quitting: Rc::new(Cell::new(false)),
            window: Some(window.window_handle()),
            closed: None,
            opening: false,
            titlebar_drag: false,
            _subscriptions: widgets.subscriptions,
        };
        app.close_to_tray(window, cx);
        window.focus(&app.focus, cx);
        app
    }

    /// Hide the window to the tray. Where a window cannot be hidden it has to
    /// close: this keeps the app alive without it and returns `true`, and the
    /// caller closes the window.
    fn hide_to_tray(app: &WeakEntity<Self>, window: &mut Window, cx: &mut App) -> bool {
        app.update(cx, |app, _| app.stop_picking()).ok();
        if crate::shell::hide(window) {
            return false;
        }
        let Some(entity) = app.upgrade() else {
            return true;
        };
        // The window owned the app; from here on the app owns itself, and
        // closing the last window must not end the program.
        cx.set_quit_mode(QuitMode::Explicit);
        let bounds = window.inner_window_bounds();
        entity.clone().update(cx, |app, _| {
            app.window = None;
            app.closed = Some(Closed {
                bounds,
                _app: entity,
            });
        });
        true
    }

    /// Open a new window on this app after `hide_to_tray` closed the last one.
    fn reopen(&mut self, cx: &mut Context<Self>) {
        let Some(closed) = self.closed.as_ref() else {
            return;
        };
        if std::mem::replace(&mut self.opening, true) {
            return;
        }
        let options = crate::window_options(closed.bounds);
        let app = cx.entity();
        let opened = open_window(options, cx, {
            let app = app.clone();
            move |window, cx| {
                app.update(cx, |app, cx| app.attach(window, cx));
                app
            }
        });
        cx.spawn(async move |_, cx| {
            if let Err(error) = opened.await {
                tracing::error!("could not open the window: {error}");
                app.update(cx, |app, _| app.opening = false);
            }
        })
        .detach();
    }

    /// Move the app into a new window. Typed text survives, as it does where
    /// the window is only hidden.
    fn attach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let widgets = Widgets::new(&self.snapshot, window, cx);
        for (old, new) in [
            (&self.app_filter, &widgets.app_filter),
            (&self.kind_filter, &widgets.kind_filter),
            (&self.command_input, &widgets.command_input),
            (&self.rename_input, &widgets.rename_input),
            (&self.preset_input, &widgets.preset_input),
            (&self.ha_url_input, &widgets.ha_url_input),
            (&self.ha_token_input, &widgets.ha_token_input),
            (&self.ha_filter, &widgets.ha_filter),
        ] {
            let text = old.read(cx).value();
            new.update(cx, |input, cx| input.set_value(text, window, cx));
        }
        self.label_input = widgets.label_input;
        self.app_filter = widgets.app_filter;
        self.kind_filter = widgets.kind_filter;
        self.command_input = widgets.command_input;
        self.rename_input = widgets.rename_input;
        self.preset_input = widgets.preset_input;
        self.ha_url_input = widgets.ha_url_input;
        self.ha_token_input = widgets.ha_token_input;
        self.ha_filter = widgets.ha_filter;
        self._subscriptions = widgets.subscriptions;
        self._subscriptions
            .push(cx.observe_window_appearance(window, |app, _window, cx| {
                if app.snapshot.theme == ThemePref::System {
                    crate::theme::apply(ThemePref::System, cx);
                    cx.notify();
                }
            }));
        // Filled again from the snapshot when the forms render.
        self.clear_form_fields();
        self.window_title.clear();
        self.prompt_shown = false;

        self.close_to_tray(window, cx);
        self.window = Some(window.window_handle());
        self.closed = None;
        self.opening = false;
        window.focus(&self.focus, cx);
        window.activate_window();
    }

    /// Make the system's close button hide to the tray, if there is one.
    fn close_to_tray(&self, window: &mut Window, cx: &mut Context<Self>) {
        let quitting = self.quitting.clone();
        let has_tray = self.tray.is_some();
        let app = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            quitting.get() || !has_tray || Self::hide_to_tray(&app, window, cx)
        });
    }

    pub(crate) fn clear_form_fields(&self) {
        self.field_subs.borrow_mut().clear();
        self.field_inputs.borrow_mut().clear();
        self.field_textareas.borrow_mut().clear();
    }

    pub(crate) fn send(&self, command: Command) {
        self.core.send(command);
    }

    fn stop_picking(&self) {
        if self.snapshot.pick_mode {
            self.send(Command::SetPickMode { on: false });
        }
    }

    /// Open a page.
    pub(crate) fn go(&mut self, page: Page, cx: &mut Context<Self>) {
        if page != Page::Buttons {
            self.stop_picking();
        }
        self.page = page;
        cx.notify();
    }

    pub(crate) fn palette(&self, cx: &Context<Self>) -> Palette {
        palette(cx.theme())
    }

    /// Native open dialog (GPUI's own, see ADR 0006). The core reads and
    /// validates the file; cancelling does nothing, a dialog failure is shown.
    fn pick_profile_to_import(&mut self, cx: &mut Context<Self>) {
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
                self.hud.close_all(cx);
                // Let go of the app, so that the core shuts down in order.
                self.closed = None;
                cx.quit();
            }
            Pending::Reset => self.send(Command::ResetToDefault),
            Pending::Import => self.pick_profile_to_import(cx),
            Pending::ApplyBuiltIn(id) => self.send(Command::ApplyBuiltInPreset { id }),
            Pending::ApplyUser(name) => self.send(Command::ApplyUserPreset { name }),
            Pending::DeleteUser(name) => self.send(Command::DeleteUserPreset { name }),
        }
        cx.notify();
    }

    fn answer(&mut self, save: Option<bool>, cx: &mut Context<Self>) {
        self.prompt_shown = false;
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

    /// The unsaved-changes question as a kit dialog. The three answers map to
    /// `answer`; closing the dialog any other way (Esc, the corner button) is a
    /// cancel.
    fn open_prompt(&mut self, pending: Pending, window: &mut Window, cx: &mut Context<Self>) {
        let entity = cx.entity();
        let is_delete = matches!(pending, Pending::DeleteUser(_));
        let title = if is_delete {
            "Delete preset"
        } else {
            "Unsaved changes"
        };
        let text = match &pending {
            Pending::DeleteUser(name) => {
                format!("Delete the preset '{name}'? This cannot be undone.")
            }
            _ => format!(
                "The profile has changes that are not saved. Save them before {}?",
                pending.verb()
            ),
        };
        window.open_dialog(cx, move |dialog, _, cx| {
            let answer = |entity: &Entity<Self>, save: Option<bool>| {
                let entity = entity.clone();
                move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    entity.update(cx, |app, cx| app.answer(save, cx));
                    window.close_dialog(cx);
                }
            };
            let cancel = Button::new("ask-cancel")
                .outline()
                .label("Cancel")
                .on_click(answer(&entity, None));
            let discard = Button::new("ask-discard")
                .label(if is_delete { "Delete" } else { "Don't save" })
                .on_click(answer(&entity, Some(false)));
            let discard = if is_delete {
                discard.danger()
            } else {
                discard.outline()
            };
            dialog
                .title(title)
                .w(px(420.))
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(text.clone()),
                )
                .footer(
                    h_flex()
                        .gap_2()
                        .justify_end()
                        .child(cancel)
                        .child(discard)
                        .when(!is_delete, |this| {
                            this.child(
                                Button::new("ask-save")
                                    .primary()
                                    .label("Save")
                                    .on_click(answer(&entity, Some(true))),
                            )
                        }),
                )
                .on_close({
                    let entity = entity.clone();
                    move |_, _, cx| {
                        entity.update(cx, |app, cx| app.answer(None, cx));
                    }
                })
        });
    }

    /// Run what was clicked in the tray menu.
    fn poll_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // `--hidden`: start in the tray, unless there is no tray to find it in.
        if std::mem::take(&mut self.start_hidden) && self.tray.is_some() {
            let app = cx.weak_entity();
            window.defer(cx, move |window, cx| {
                if Self::hide_to_tray(&app, window, cx) {
                    window.remove_window();
                }
            });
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
        // Messages are kit notifications: they stack, time themselves out and
        // can be dismissed. The page code only sets `message`.
        if let Some((level, text)) = self.message.take() {
            let kind = match level {
                Level::Success => NotificationType::Success,
                Level::Warning => NotificationType::Warning,
                Level::Error => NotificationType::Error,
                Level::Info => NotificationType::Info,
            };
            window.push_notification(Notification::new().message(text).with_type(kind), cx);
        }
        if let Some(pending) = self.asking.clone()
            && !self.prompt_shown
        {
            self.prompt_shown = true;
            self.open_prompt(pending, window, cx);
        }
        let actions = std::mem::take(&mut self.pending_tray);
        for action in actions.into_iter().chain(self.tray_actions()) {
            match action {
                TrayAction::Show => {
                    crate::shell::show(window);
                    window.activate_window();
                    self.mention_update();
                }
                TrayAction::ToggleCheatSheet => {
                    self.toggle_cheat_sheet(cx);
                }
                TrayAction::Quit => {
                    crate::shell::show(window);
                    window.activate_window();
                    self.request(Pending::Quit, cx);
                }
                TrayAction::Send(command) => self.send(command),
            }
        }
    }

    /// The tray while no window is open.
    fn poll_closed(&mut self, cx: &mut Context<Self>) {
        let actions = std::mem::take(&mut self.pending_tray);
        for action in actions.into_iter().chain(self.tray_actions()) {
            match action {
                TrayAction::Show => {
                    self.mention_update();
                    self.reopen(cx);
                }
                TrayAction::ToggleCheatSheet => {
                    self.toggle_cheat_sheet(cx);
                }
                TrayAction::Quit => self.request(Pending::Quit, cx),
                TrayAction::Send(command) => self.send(command),
            }
        }
        // The unsaved-changes question needs a window to be asked in.
        if self.asking.is_some() {
            self.reopen(cx);
        }
    }

    /// Clicks in the tray, and second launches, since the last call.
    fn tray_actions(&self) -> Vec<TrayAction> {
        let mut actions = Vec::new();
        while let Ok(wake) = self.wake.try_recv() {
            actions.push(match wake {
                WakeKind::Show => TrayAction::Show,
                WakeKind::ToggleCheatSheet => TrayAction::ToggleCheatSheet,
            });
        }
        if let Some(tray) = self.tray.as_ref() {
            actions.extend(tray.poll());
        }
        actions
    }

    pub(crate) fn toggle_cheat_sheet(&mut self, cx: &mut Context<Self>) {
        let snapshot = self.snapshot.clone();
        let settings = snapshot.hud.clone();
        let mut hud = std::mem::take(&mut self.hud);
        hud.toggle_cheat_sheet(snapshot, &settings, cx, |app| &mut app.hud);
        self.hud = hud;
    }

    pub(crate) fn preview_osd(&mut self, cx: &mut Context<Self>) {
        let settings = self.snapshot.hud.clone();
        let main_active = self.main_window_active(cx);
        let payload = OsdPayload {
            kind: HudKind::Preset,
            icon: HudIcon::OctoPad,
            detail: "OctoPad HUD ready".into(),
            key_hint: None,
            repeat: 1,
        };
        let mut hud = std::mem::take(&mut self.hud);
        hud.show_osd(payload, &settings, main_active, cx, |app| &mut app.hud);
        self.hud = hud;
    }

    fn main_window_active(&self, cx: &mut App) -> bool {
        self.window.is_some_and(|w| {
            w.update(cx, |_, window, _| window.is_window_active())
                .unwrap_or(false)
        })
    }

    /// Every time the window opens, say that an update waits.
    fn mention_update(&mut self) {
        if self.message.is_none()
            && let Some(text) = self.snapshot.updates.headline()
        {
            self.message = Some((Level::Info, text));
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
            if self.history.len() > 100 {
                self.history.remove(0);
            }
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

    /// A new press arrived: light its key, and repaint once it should go out.
    fn light_pressed_key(&mut self, cx: &mut Context<Self>) {
        let Some(press) = self.snapshot.last_press else {
            return;
        };
        if press.seq == self.seen_press {
            return;
        }
        self.seen_press = press.seq;
        if self.snapshot.pick_mode {
            // Open what was pressed: the key and how it was pressed.
            self.wanted = Some((press.index, press.trigger));
        }
        self.flash = Some(PressFlash {
            mode: press.mode.index() as u8,
            index: press.index,
            at: Instant::now(),
        });
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(FLASH_FOR + Duration::from_millis(20))
                .await;
            this.update(cx, |_, cx| cx.notify()).ok();
        })
        .detach();
    }

    /// Whether the pad's key `index` was pressed a moment ago, on the layer
    /// the window is showing.
    pub(crate) fn key_lit(&self, index: usize) -> bool {
        self.flash.as_ref().is_some_and(|flash| {
            flash.mode == self.snapshot.mode_index
                && flash.index as usize == index
                && flash.at.elapsed() < FLASH_FOR
        })
    }

    fn apply(&mut self, update: Update, cx: &mut Context<Self>) {
        match update {
            Update::Snapshot(snapshot) => {
                if let Some(tray) = self.tray.as_mut() {
                    tray.sync(&snapshot);
                }
                self.snapshot = snapshot;
                self.hud.sync_snapshot(self.snapshot.clone(), cx);
                self.light_pressed_key(cx);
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
                Event::Hud {
                    kind,
                    title,
                    detail,
                    mode,
                    action,
                } => {
                    if !self.snapshot.pick_mode {
                        let settings = self.snapshot.hud.clone();
                        if kind == HudKind::Layer && settings.cheat_sheet_on_layer_switch {
                            let snapshot = self.snapshot.clone();
                            let mut hud = std::mem::take(&mut self.hud);
                            hud.show_cheat_sheet(snapshot, mode, false, &settings, cx, |app| {
                                &mut app.hud
                            });
                            self.hud = hud;
                        } else if settings.osd_enabled {
                            let main_active = self.main_window_active(cx);
                            let icon = resolve_osd_icon(kind, action.as_deref(), &detail);
                            let key_hint = matches!(kind, HudKind::Action | HudKind::Error)
                                .then_some(title)
                                .filter(|t| t.starts_with('B'));
                            let payload = OsdPayload {
                                kind,
                                icon,
                                detail,
                                key_hint,
                                repeat: 1,
                            };
                            let mut hud = std::mem::take(&mut self.hud);
                            hud.show_osd(payload, &settings, main_active, cx, |app| &mut app.hud);
                            self.hud = hud;
                        }
                    }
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

    /// Set the inspector up when it moves to another layer, button or trigger:
    /// searches and half-made choices belong to the key they were made for.
    fn follow_target(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let button = (self.snapshot.mode_index, self.snapshot.selected_button);
        let before = self.shown.map(|(mode, index, _)| (mode, index));
        let wanted = self.wanted.filter(|(index, _)| *index == button.1);
        if let Some((_, trigger)) = wanted {
            self.trigger_tab = trigger;
            self.wanted = None;
        } else if before != Some(button) {
            self.trigger_tab = Trigger::Single;
        }
        let target = (button.0, button.1, self.trigger_tab);
        if self.shown == Some(target) {
            return;
        }
        self.shown = Some(target);
        self.picking = None;
        self.advanced = false;
        self.recording = None;
        self.ha_domain = None;
        for filter in [&self.app_filter, &self.ha_filter, &self.kind_filter] {
            filter.update(cx, |input, cx| input.set_value("", window, cx));
        }
        // A field keeps what is typed in it while it has the keyboard, so it
        // must not carry over to another key.
        self.clear_form_fields();
        if before.is_some_and(|before| before != button) {
            window.focus(&self.focus, cx);
        }
        // Open what still needs work, or auto-expand the single action so
        // users can edit immediately without an extra click.
        let actions = self.snapshot.active_button.actions(self.trigger_tab);
        self.open_row = actions
            .iter()
            .position(|action| !action.is_ready())
            .or_else(|| {
                let real: Vec<usize> = actions
                    .iter()
                    .enumerate()
                    .filter(|(_, a)| !a.is_none())
                    .map(|(i, _)| i)
                    .collect();
                (real.len() == 1).then_some(real[0])
            })
            .map(|index| (self.trigger_tab, index));
    }

    fn title_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let radii = window_corner_radii(window, cx);
        h_flex()
            .id("titlebar")
            .w_full()
            .h(px(60.))
            .flex_none()
            .px_4()
            .gap_3()
            .items_center()
            .bg(p.bg())
            .rounded_tl(radii.top_left)
            .rounded_tr(radii.top_right)
            .border_b_1()
            .border_color(p.border())
            .window_control_area(WindowControlArea::Drag)
            // On Linux, `WindowControlArea::Drag` is a no-op under CSD, so ask
            // the Wayland/X11 compositor to move/maximize/show the window menu.
            .when(cfg!(target_os = "linux"), |bar| {
                bar.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, event: &MouseDownEvent, window, _| {
                        if window.default_prevented() {
                            app.titlebar_drag = false;
                            return;
                        }
                        if event.click_count >= 2 {
                            app.titlebar_drag = false;
                            window.zoom_window();
                            return;
                        }
                        app.titlebar_drag = true;
                    }),
                )
                .on_mouse_down_out(cx.listener(|app, _, _, _| {
                    app.titlebar_drag = false;
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|app, _, _, _| {
                        app.titlebar_drag = false;
                    }),
                )
                .on_mouse_move(cx.listener(|app, event: &MouseMoveEvent, window, cx| {
                    if event.pressed_button != Some(MouseButton::Left) {
                        app.titlebar_drag = false;
                        return;
                    }
                    if app.titlebar_drag {
                        app.titlebar_drag = false;
                        gpui_kit::base::TextSelection::end(window, cx);
                        cx.stop_active_drag(window);
                        window.start_window_move();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    |event: &MouseDownEvent, window, _| {
                        if !window.default_prevented()
                            && matches!(window.window_decorations(), Decorations::Client { .. })
                        {
                            window.show_window_menu(event.position);
                        }
                    },
                )
            })
            .child(self.menu_button(cx))
            .child(self.file_menu_button(cx))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(img(self.logo.clone()).size(px(26.)))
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
            .child(self.cheat_sheet_button(cx))
            .child(self.undo_button(cx))
            .child(self.save_button(cx))
            .child(self.window_lights(window, cx))
    }

    /// Minimize, maximize and close as round lights like macOS, kept in the
    /// Windows order (minimize, maximize, close from left to right).
    fn window_lights(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let maximized = window.is_maximized();
        let light = |id: &'static str, colour: u32, glyph: &'static str, run: LightAction| {
            div()
                .id(id)
                .group(id)
                .occlude()
                .size(px(14.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .bg(rgb(colour))
                .border_1()
                .border_color(hsla(0., 0., 0., 0.25))
                .hover(|style| style.opacity(0.85))
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .on_click(move |_, window, cx| run(window, cx))
                .child(
                    div()
                        .text_color(rgb(0x3b2a00))
                        .text_size(px(10.))
                        .font_weight(FontWeight::BOLD)
                        .invisible()
                        .group_hover(id, |style| style.visible())
                        .child(glyph),
                )
        };
        let has_tray = self.tray.is_some();
        let app = cx.weak_entity();
        h_flex()
            .gap_2()
            .ml_2()
            .child(light(
                "light-min",
                0xfebc2e,
                "–",
                Rc::new(|window, _| window.minimize_window()),
            ))
            .child(light(
                "light-max",
                0x28c840,
                if maximized { "❐" } else { "+" },
                Rc::new(|window, _| window.zoom_window()),
            ))
            .child(light(
                "light-close",
                0xff5f57,
                "×",
                Rc::new(move |window, cx| {
                    // `remove_window` skips the close handler, so go to the tray
                    // here exactly like the handler does.
                    if !has_tray || Self::hide_to_tray(&app, window, cx) {
                        window.remove_window();
                    }
                }),
            ))
    }

    fn menu_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        Button::new("menu")
            // Inside the title bar a plain child is part of the drag area and the
            // system swallows the click; occluding makes it an ordinary button.
            .occlude()
            .ghost()
            .icon(IconName::PanelLeft)
            .tooltip("Show or hide the sidebar")
            .on_click(cx.listener(|app, _, _, cx| {
                app.sidebar_collapsed = !app.sidebar_collapsed;
                cx.notify();
            }))
    }

    /// One entry of the Menu dropdown: runs `run` on the window, then repaints.
    pub(crate) fn menu_item(
        entity: &Entity<Self>,
        label: impl Into<SharedString>,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> PopupMenuItem {
        let entity = entity.clone();
        PopupMenuItem::new(label).on_click(move |_, _, cx| {
            entity.update(cx, |app, cx| {
                run(app, cx);
                cx.notify();
            });
        })
    }

    /// The Python window's Menu: Save, Save as preset, Profiles, Built-in
    /// presets, About. Every entry does what its page button does.
    fn file_menu_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        // Occluded by a wrapper: the popover listens for the mouse itself, and a
        // bare title-bar child would start a window drag instead.
        let button = Button::new("file-menu")
            .outline()
            .label("Menu")
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let mut menu = menu
                    .min_w(px(260.))
                    .item(Self::menu_item(&entity, "Save", |app, _| {
                        app.send(Command::Save)
                    }))
                    .item(Self::menu_item(&entity, "Save as Preset…", |app, cx| {
                        app.go(Page::Profiles, cx)
                    }))
                    .separator()
                    .label("Profiles")
                    .item(Self::menu_item(&entity, "Import Profile…", |app, cx| {
                        app.request(Pending::Import, cx)
                    }))
                    .item(Self::menu_item(&entity, "Export Profile…", |app, cx| {
                        app.pick_profile_to_export(cx)
                    }))
                    .separator()
                    .label("Built-in Presets");
                for (id, name, _) in octopad_core::config::BUILT_IN_PRESETS.iter() {
                    let id = id.to_string();
                    menu = menu.item(Self::menu_item(
                        &entity,
                        name.to_string(),
                        move |app, cx| app.request(Pending::ApplyBuiltIn(id.clone()), cx),
                    ));
                }
                menu.separator()
                    .item(Self::menu_item(
                        &entity,
                        "Show Cheat Sheet (Ctrl+/)",
                        |app, cx| app.toggle_cheat_sheet(cx),
                    ))
                    .item(Self::menu_item(&entity, "About OctoPad", |app, cx| {
                        app.settings_tab = SettingsTab::General;
                        app.go(Page::Settings, cx)
                    }))
            });
        div()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .child(button)
    }

    fn cheat_sheet_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        Button::new("header-cheat-sheet")
            .occlude()
            .ghost()
            .icon(IconName::BookOpen)
            .tooltip("Show Cheat Sheet (Ctrl+/)")
            .on_click(cx.listener(|app, _, _, cx| {
                app.toggle_cheat_sheet(cx);
                cx.notify();
            }))
    }

    fn undo_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        Button::new("undo")
            .occlude()
            .ghost()
            .icon(IconName::Undo2)
            .tooltip("Undo the last change to the buttons (Ctrl+Z)")
            .disabled(!self.snapshot.can_undo)
            .on_click(cx.listener(|app, _, _, cx| {
                app.send(Command::Undo);
                cx.notify();
            }))
    }

    fn save_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let dirty = self.snapshot.dirty;
        let button = Button::new("save")
            .occlude()
            .label(if dirty { "Save •" } else { "Save" })
            .on_click(cx.listener(|app, _, _, cx| {
                app.send(Command::Save);
                cx.notify();
            }));
        if dirty {
            button.primary()
        } else {
            button.outline()
        }
    }

    fn clickable_pill(
        &self,
        id: &'static str,
        colour: u32,
        label: &str,
        tip: &'static str,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        let p = self.palette(cx);
        let tint: Hsla = rgb(colour).into();
        h_flex()
            .id(id)
            .occlude()
            .cursor_pointer()
            .gap_1()
            .items_center()
            .px_2()
            .py_1()
            .rounded_full()
            .border_1()
            .border_color(Hsla { a: 0.40, ..tint })
            .bg(Hsla { a: 0.12, ..tint })
            .hover(|style| style.bg(Hsla { a: 0.22, ..tint }))
            .text_xs()
            .text_color(if colour == p.muted {
                p.muted()
            } else {
                rgb(colour)
            })
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
            })
            .on_click(cx.listener(move |app, _, _, cx| {
                on_click(app, cx);
            }))
            .child(div().size(px(6.)).rounded_full().bg(tint))
            .child(label.to_string())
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
            .child(self.clickable_pill(
                "pill-usb",
                if usb { p.ok } else { p.muted },
                &format!("USB {}", if usb { "Connected" } else { "Off" }),
                "Open Pad connection settings",
                cx,
                |app, cx| {
                    app.settings_tab = SettingsTab::Pad;
                    app.go(Page::Settings, cx);
                },
            ))
            .child(self.clickable_pill(
                "pill-bt",
                if ble { p.ok } else { p.muted },
                &format!("BT {}", if ble { "Connected" } else { "Off" }),
                "Open Bluetooth & connection settings",
                cx,
                |app, cx| {
                    app.settings_tab = SettingsTab::Pad;
                    app.go(Page::Settings, cx);
                },
            ))
            .child({
                let (health, text) = crate::tray::ha_label(&snapshot.ha);
                let colour = match health {
                    crate::tray::HaHealth::Connected => p.ok,
                    crate::tray::HaHealth::Checking => p.warn,
                    crate::tray::HaHealth::Disconnected => p.err,
                    crate::tray::HaHealth::NotConfigured => p.muted,
                };
                self.clickable_pill(
                    "pill-ha",
                    colour,
                    text,
                    "Open Home Assistant integration",
                    cx,
                    |app, cx| {
                        app.integrations_tab = IntegrationsTab::HomeAssistant;
                        app.go(Page::Integrations, cx);
                    },
                )
            })
            .when(snapshot.device.active_host.is_some(), |row| {
                let host = snapshot.device.active_host.unwrap_or(0);
                row.child(self.clickable_pill(
                    "pill-host",
                    p.accent,
                    &format!("Host {host}"),
                    "Open Host keymap settings",
                    cx,
                    |app, cx| {
                        app.settings_tab = SettingsTab::Pad;
                        app.go(Page::Settings, cx);
                    },
                ))
            })
            .child(self.clickable_pill(
                "pill-link",
                if policy == octopad_core::InputLinkPolicy::Auto {
                    p.muted
                } else {
                    p.accent
                },
                &format!("Input: {}", title_case(policy.as_str())),
                "Choose Auto, Wired, or Bluetooth input",
                cx,
                |app, cx| {
                    app.settings_tab = SettingsTab::Pad;
                    app.go(Page::Settings, cx);
                },
            ))
    }

    fn sidebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let radii = window_corner_radii(window, cx);
        let collapsed = self.sidebar_collapsed;
        let pending = self.snapshot.updates.pending_count();
        let menu = SidebarMenu::new().children(PAGES.map(|(page, label, icon)| {
            let item = SidebarMenuItem::new(label)
                .icon(match icon {
                    NavIcon::Dashboard => gpui_kit::component::Icon::new(
                        gpui_kit::component::IconName::LayoutDashboard,
                    ),
                    NavIcon::Presets => gpui_kit::component::Icon::new(IconName::Sparkles),
                    NavIcon::Integrations => gpui_kit::component::Icon::new(IconName::Plug),
                    NavIcon::Settings => {
                        gpui_kit::component::Icon::new(gpui_kit::component::IconName::Settings)
                    }
                })
                .active(self.page == page);
            // A badge on Settings (Updates is in it) while something can be installed, in the
            // accent colour so it stands out from the other entries.
            let item = if page == Page::Settings && pending > 0 {
                let accent = p.accent;
                item.suffix(move |_, _| {
                    div()
                        .size(px(18.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgb(accent))
                        .text_color(rgb(0xffffff))
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .child(pending.to_string())
                })
            } else {
                item
            };
            item.on_click(cx.listener(move |app, _, _, cx| {
                app.go(page, cx);
            }))
        }));
        let is_dark = p.dark;
        Sidebar::<SidebarMenu>::new("nav")
            .w(px(if collapsed { 48. } else { 212. }))
            .collapsed(collapsed)
            .rounded_bl(radii.bottom_left)
            .child(menu)
            .footer(SidebarFooter::new().child(if collapsed {
                v_flex()
                    .w_full()
                    .items_center()
                    .gap_1()
                    .child(
                        Button::new("sb-theme-collapsed")
                            .ghost()
                            .xsmall()
                            .icon(if is_dark {
                                IconName::Sun
                            } else {
                                IconName::Moon
                            })
                            .tooltip("Switch Light / Dark theme")
                            .on_click(cx.listener(move |app, _, _, cx| {
                                let next = if is_dark {
                                    ThemePref::Light
                                } else {
                                    ThemePref::Dark
                                };
                                app.send(Command::SetTheme { theme: next });
                                crate::theme::apply(next, cx);
                                cx.notify();
                            })),
                    )
                    .into_any_element()
            } else {
                h_flex()
                    .w_full()
                    .px_2()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted())
                            .child(format!("v{}", self.snapshot.app_version)),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("sb-theme")
                            .ghost()
                            .xsmall()
                            .icon(if is_dark {
                                IconName::Sun
                            } else {
                                IconName::Moon
                            })
                            .tooltip(if is_dark {
                                "Switch to Light mode"
                            } else {
                                "Switch to Dark mode"
                            })
                            .on_click(cx.listener(move |app, _, _, cx| {
                                let next = if is_dark {
                                    ThemePref::Light
                                } else {
                                    ThemePref::Dark
                                };
                                app.send(Command::SetTheme { theme: next });
                                crate::theme::apply(next, cx);
                                cx.notify();
                            })),
                    )
                    .into_any_element()
            }))
    }
}

#[derive(Clone, Copy)]
enum NavIcon {
    Dashboard,
    Presets,
    Integrations,
    Settings,
}

/// The pages in the order of the sidebar and of Ctrl+1, Ctrl+2, ...
const PAGES: [(Page, &str, NavIcon); 4] = [
    (Page::Buttons, "Buttons", NavIcon::Dashboard),
    (Page::Profiles, "Presets & Ideas", NavIcon::Presets),
    (Page::Integrations, "Integrations", NavIcon::Integrations),
    (Page::Settings, "Settings", NavIcon::Settings),
];

fn page_for_digit(key: &str) -> Option<Page> {
    let number = key.parse::<usize>().ok()?;
    PAGES.get(number.checked_sub(1)?).map(|(page, _, _)| *page)
}

/// The key next to `index` on the pad (two rows of four) in the direction of
/// an arrow key; `None` at the edge and for any other key.
fn neighbour(index: u8, key: &str) -> Option<u8> {
    let (row, column) = (index / 4, index % 4);
    match key {
        "left" if column > 0 => Some(index - 1),
        "right" if column < 3 => Some(index + 1),
        "up" if row > 0 => Some(index - 4),
        "down" if row < 1 => Some(index + 4),
        _ => None,
    }
}

/// A tiny fluent conditional, since GPUI 0.3 no longer exports its own.
pub(crate) trait WhenExt: Sized {
    fn when(self, condition: bool, then: impl FnOnce(Self) -> Self) -> Self {
        if condition { then(self) } else { self }
    }
}

impl<T: Sized> WhenExt for T {}

/// A status pill: a tinted chip with a dot, so the text keeps its contrast on
/// any surface (a solid green fill made the light text unreadable).
pub(crate) fn pill(p: &Palette, colour: u32, label: &str) -> impl IntoElement {
    let tint: Hsla = rgb(colour).into();
    h_flex()
        .gap_1()
        .items_center()
        .px_2()
        .py_1()
        .rounded_full()
        .border_1()
        .border_color(Hsla { a: 0.45, ..tint })
        .bg(Hsla { a: 0.14, ..tint })
        .text_xs()
        .text_color(if colour == p.muted {
            p.muted()
        } else {
            rgb(colour)
        })
        .child(div().size(px(6.)).rounded_full().bg(tint))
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
        self.follow_target(window, cx);
        let p = self.palette(cx);
        let radii = window_corner_radii(window, cx);
        let page = self.page;
        v_flex()
            .track_focus(&self.focus)
            .size_full()
            .overflow_hidden()
            .rounded_tl(radii.top_left)
            .rounded_tr(radii.top_right)
            .rounded_bl(radii.bottom_left)
            .rounded_br(radii.bottom_right)
            .bg(p.bg())
            .text_color(p.text())
            .on_key_down(cx.listener(|app, event: &KeyDownEvent, window, cx| {
                let keys = &event.keystroke;
                // A held key repeats after a recording took its first press.
                if keys.key == "s" && keys.modifiers.control && !event.is_held && app.snapshot.dirty
                {
                    app.send(Command::Save);
                }
                // A text field takes Ctrl+Z for its own text first.
                if keys.key == "z" && keys.modifiers.control && app.snapshot.can_undo {
                    app.send(Command::Undo);
                }
                if keys.modifiers.control
                    && !keys.modifiers.alt
                    && let Some(page) = page_for_digit(&keys.key)
                {
                    app.go(page, cx);
                }
                if keys.key == "/" && keys.modifiers.control && !event.is_held {
                    app.toggle_cheat_sheet(cx);
                }
                // The arrows belong to a field or list while one has the keyboard.
                if app.page == Page::Buttons
                    && !keys.modifiers.modified()
                    && app.focus.is_focused(window)
                    && let Some(index) = neighbour(app.snapshot.selected_button, &keys.key)
                {
                    app.wanted = None;
                    app.send(Command::SelectButton { index });
                }
            }))
            .child(self.title_bar(window, cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.sidebar(window, cx))
                    .child(
                        v_flex().flex_1().min_w_0().h_full().child(
                            // A new page fades in; the animation id carries the page so
                            // it restarts on every switch and not on every repaint.
                            div()
                                .size_full()
                                .flex()
                                .flex_col()
                                .child(match page {
                                    Page::Buttons => {
                                        self.page_buttons(window, cx).into_any_element()
                                    }
                                    Page::Profiles => {
                                        self.page_profiles(window, cx).into_any_element()
                                    }
                                    Page::Integrations => {
                                        self.page_integrations(window, cx).into_any_element()
                                    }
                                    Page::Settings => {
                                        self.page_settings(window, cx).into_any_element()
                                    }
                                })
                                .with_animation(
                                    ("page", page as usize),
                                    Animation::new(Duration::from_millis(220))
                                        .with_easing(ease_out_quint()),
                                    |element, delta| element.opacity(delta),
                                ),
                        ),
                    ),
            )
            .when(self.snapshot.dirty, |root| {
                root.child(
                    h_flex()
                        .w_full()
                        .flex_none()
                        .px_4()
                        .py_2()
                        .gap_3()
                        .items_center()
                        .bg(p.panel())
                        .border_t_1()
                        .border_color(p.border())
                        .child(pill(&p, p.warn, "Unsaved changes"))
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.muted())
                                .child("Save to apply and sync your latest edits to the pad."),
                        )
                        .child(div().flex_1())
                        .child(
                            Button::new("bar-undo")
                                .small()
                                .outline()
                                .disabled(!self.snapshot.can_undo)
                                .label("Undo")
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.send(Command::Undo);
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("bar-save")
                                .small()
                                .primary()
                                .label("Save & Sync")
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.send(Command::Save);
                                    cx.notify();
                                })),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // `use super::*` brings in gpui's own `test` attribute; ask for std's.
    #[::core::prelude::v1::test]
    fn the_arrows_walk_the_pad_and_stop_at_its_edges() {
        assert_eq!(neighbour(0, "right"), Some(1));
        assert_eq!(neighbour(3, "right"), None, "no jump to the next row");
        assert_eq!(neighbour(4, "left"), None);
        assert_eq!(neighbour(2, "down"), Some(6));
        assert_eq!(neighbour(6, "up"), Some(2));
        assert_eq!(neighbour(6, "down"), None);
        assert_eq!(neighbour(6, "x"), None);
    }

    #[::core::prelude::v1::test]
    fn the_digits_open_the_pages_in_sidebar_order() {
        assert_eq!(page_for_digit("1"), Some(Page::Buttons));
        assert_eq!(page_for_digit("2"), Some(Page::Profiles));
        assert_eq!(page_for_digit("3"), Some(Page::Integrations));
        assert_eq!(page_for_digit("4"), Some(Page::Settings));
        assert_eq!(page_for_digit("0"), None);
        assert_eq!(page_for_digit("5"), None);
        assert_eq!(page_for_digit("s"), None);
    }
}
