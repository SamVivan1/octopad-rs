//! Page bodies. Every value comes from the snapshot; every interaction is a
//! [`Command`] sent to the core.

use gpui_kit::component::input::Input;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use octopad_core::{Action, Command, Direction, InputLinkPolicy, Level, TimingField, Trigger};

use crate::app::{OctoPadApp, WhenExt, pill, title_case};
use crate::theme::Palette;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Buttons,
    Console,
    Profiles,
    Settings,
    Updates,
}

fn card(p: &Palette) -> Div {
    v_flex()
        .bg(p.card())
        .border_1()
        .border_color(p.border())
        .rounded_lg()
        .p_4()
        .gap_3()
}

pub(crate) fn muted_text(p: &Palette, text: impl Into<SharedString>) -> impl IntoElement {
    div().text_xs().text_color(p.muted()).child(text.into())
}

fn action_colour(p: &Palette, trigger: Trigger) -> u32 {
    match trigger {
        Trigger::Single => p.trigger_single,
        Trigger::Double => p.trigger_double,
        Trigger::Hold => p.trigger_hold,
    }
}

/// A one-line description of what an action does, for the cards and rows.
pub(crate) fn action_summary(action: &Action) -> String {
    match action.kind.as_str() {
        "none" | "" => "Nothing".into(),
        "shortcut" => {
            let mut parts = action.strings_field("modifiers");
            parts.push(action.str_field("key").to_string());
            parts
                .into_iter()
                .filter(|part| !part.is_empty())
                .map(|part| title_case(&part))
                .collect::<Vec<_>>()
                .join(" + ")
        }
        "text" => format!("“{}”", action.str_field("text")),
        "media" => action.str_field("mediaKey").replace('_', " "),
        "audio_output" => format!("{} sinks", action.array_field("sinks").len()),
        "launch_app" => {
            let name = action.str_field("appName");
            if name.is_empty() {
                "Pick an app".into()
            } else {
                name.into()
            }
        }
        "system_action" => {
            let name = action.str_field("presetName");
            if name.is_empty() {
                action.str_field("presetId").into()
            } else {
                name.into()
            }
        }
        "bash_script" => action.str_field("script").chars().take(32).collect(),
        "home_assistant" => {
            let name = action.str_field("friendlyName");
            if name.is_empty() {
                let entity = action.str_field("entityId");
                if entity.is_empty() {
                    "Pick an entity".into()
                } else {
                    entity.into()
                }
            } else {
                name.into()
            }
        }
        "ha_webhook" => action.str_field("url").to_string(),
        "delay" => format!("{} s", action.f64_field("seconds").unwrap_or(0.0)),
        "mode_toggle" => "Switch Desktop / HA".into(),
        "host_switch" => format!("Host: {}", action.str_field("host")),
        other => Action::label_for_kind(other).to_string(),
    }
}

impl OctoPadApp {
    /// Show the selected button's label in the field, unless the user is typing
    /// in it (their text is what the core is about to echo back).
    fn sync_label_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        let label = self.snapshot.active_button.label.clone();
        let typing = self
            .label_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        if !typing && self.label_input.read(cx).value().as_ref() != label {
            self.label_input
                .update(cx, |input, cx| input.set_value(label, window, cx));
        }
    }

    // ---------------------------------------------------------------- buttons
    pub(crate) fn page_buttons(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.sync_label_input(window, cx);
        h_flex()
            .flex_1()
            .min_h_0()
            .items_start()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .p_4()
                    .gap_3()
                    .child(self.mode_switch(cx))
                    .child(self.key_grid(cx)),
            )
            .child(self.inspector(window, cx))
    }

    fn mode_switch(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let active = self.snapshot.mode_index;
        h_flex()
            .gap_2()
            .items_center()
            .child(
                h_flex()
                    .gap_1()
                    .p_1()
                    .rounded_lg()
                    .bg(p.panel())
                    .border_1()
                    .border_color(p.border())
                    .child(self.mode_segment(0, "Desktop", active == 0, cx))
                    .child(self.mode_segment(1, "Home Assistant", active == 1, cx)),
            )
            .child(div().flex_1())
            .child(muted_text(
                &p,
                format!(
                    "{} buttons × Single / Double / Hold",
                    self.snapshot
                        .config
                        .mode(active as usize)
                        .map(|mode| mode.buttons.len())
                        .unwrap_or(0)
                ),
            ))
    }

    fn mode_segment(
        &self,
        index: u8,
        label: &str,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.palette(cx);
        div()
            .id(("mode", index as usize))
            .h(px(28.))
            .px_3()
            .flex()
            .items_center()
            .rounded_md()
            .bg(if selected { p.accent() } else { p.panel() })
            .text_color(if selected {
                p.color(p.accent_fg)
            } else {
                p.muted()
            })
            .text_sm()
            .child(label.to_string())
            .on_click(cx.listener(move |app, _, _, cx| {
                app.send(Command::SetMode { index });
                cx.notify();
            }))
    }

    fn key_grid(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        v_flex()
            .gap_3()
            .p_4()
            .rounded_lg()
            .bg(p.panel())
            .border_1()
            .border_color(p.border())
            .children((0..2).map(|row| {
                h_flex().gap_3().children((0..4).map(|column| {
                    let index = row * 4 + column;
                    self.key_card(index, cx).into_any_element()
                }))
            }))
    }

    fn key_card(&self, index: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let selected = self.snapshot.selected_button as usize == index;
        let button = self
            .snapshot
            .config
            .button(self.snapshot.mode_index as usize, index)
            .cloned()
            .unwrap_or_default();
        let triggers = [Trigger::Single, Trigger::Double, Trigger::Hold];

        v_flex()
            .id(("key", index))
            .w(px(158.))
            .h(px(120.))
            .p_3()
            .gap_2()
            .rounded_lg()
            .bg(if selected {
                p.color(p.card_active)
            } else {
                p.card()
            })
            .border_2()
            .border_color(if selected { p.accent() } else { p.border() })
            .on_click(cx.listener(move |app, _, _, cx| {
                app.send(Command::SelectButton { index: index as u8 });
                app.kind_menu = None;
                cx.notify();
            }))
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .w(px(24.))
                            .h(px(24.))
                            .rounded_full()
                            .bg(p.accent())
                            .text_color(p.color(p.accent_fg))
                            .text_xs()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(format!("B{}", index + 1)),
                    )
                    .child(h_flex().gap_1().children(triggers.iter().map(|trigger| {
                        let bound = button
                            .actions(*trigger)
                            .iter()
                            .any(|action| !action.is_none());
                        div()
                            .w(px(8.))
                            .h(px(8.))
                            .rounded_full()
                            .bg(p.color(if bound {
                                action_colour(&p, *trigger)
                            } else {
                                p.border
                            }))
                    }))),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(p.text())
                    .child(button.label.clone()),
            )
            .child(muted_text(
                &p,
                action_summary(&button.first_action().unwrap_or_else(Action::none)),
            ))
    }

    fn inspector(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let button = &self.snapshot.active_button;
        v_flex()
            .w(px(340.))
            .h_full()
            .p_4()
            .gap_3()
            .bg(p.panel())
            .border_l_1()
            .border_color(p.border())
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div().text_xs().text_color(p.muted()).child(format!(
                                    "BUTTON B{}",
                                    self.snapshot.selected_button + 1
                                )),
                            )
                            .child(div().flex_1())
                            .child(div().text_xs().text_color(p.muted()).child(format!(
                                        "{} · pin {}",
                                        self.snapshot
                                            .config
                                            .mode(self.snapshot.mode_index as usize)
                                            .map(|mode| mode.name.as_str())
                                            .unwrap_or(""),
                                        button.pin
                                    ))),
                    )
                    .child(Input::new(&self.label_input)),
            )
            .child(self.trigger_tabs(cx))
            .child(self.trigger_section(self.trigger_tab, window, cx))
    }

    /// Single / Double / Hold, each with how many real actions it holds.
    fn trigger_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        h_flex()
            .gap_1()
            .children(Trigger::ALL.iter().map(|trigger| {
                let trigger = *trigger;
                let active = trigger == self.trigger_tab;
                let count = self
                    .snapshot
                    .active_button
                    .actions(trigger)
                    .iter()
                    .filter(|action| !action.is_none())
                    .count();
                div()
                    .id(format!("tab-{}", trigger.as_str()))
                    .flex_1()
                    .py_1()
                    .rounded_md()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .border_1()
                    .border_color(if active { p.accent() } else { p.border() })
                    .bg(if active { p.card() } else { p.panel() })
                    .text_color(if active { p.text() } else { p.muted() })
                    .child(format!("{} · {count}", trigger.label()))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.trigger_tab = trigger;
                        app.kind_menu = None;
                        cx.notify();
                    }))
            }))
    }

    fn trigger_section(
        &self,
        trigger: Trigger,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.palette(cx);
        let actions = self.snapshot.active_button.actions(trigger);
        let colour = action_colour(&p, trigger);

        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(8.)).h(px(8.)).rounded_full().bg(p.color(colour)))
                    .child(div().text_sm().text_color(p.text()).child(format!(
                        "{} · {}",
                        trigger.label(),
                        actions.len()
                    )))
                    .child(div().flex_1())
                    .child(
                        div()
                            .id(format!("add-{}", trigger.as_str()))
                            .w(px(22.))
                            .h(px(22.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .bg(p.card())
                            .border_1()
                            .border_color(p.border())
                            .text_color(p.color(colour))
                            .child("+")
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.send(Command::AddAction {
                                    trigger,
                                    action: Some(octopad_core::config::default_action("none")),
                                });
                                cx.notify();
                            })),
                    ),
            )
            .children(actions.iter().enumerate().map(|(index, action)| {
                self.action_row(trigger, index, action, actions.len(), window, cx)
                    .into_any_element()
            }))
    }

    fn action_row(
        &self,
        trigger: Trigger,
        index: usize,
        action: &Action,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.palette(cx);
        let colour = action_colour(&p, trigger);
        let kind_label = Action::label_for_kind(&action.kind);
        let summary = action_summary(action);

        h_flex()
            .gap_2()
            .p_2()
            .rounded_md()
            .bg(p.card())
            .border_1()
            .border_color(p.border())
            .child(div().w(px(3.)).h_full().rounded_full().bg(p.color(colour)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        div()
                            .id(format!("kind-{}-{index}", trigger.as_str()))
                            .text_xs()
                            .text_color(p.text())
                            .child(format!("{kind_label} ▾"))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.kind_menu = if app.kind_menu == Some(index) {
                                    None
                                } else {
                                    Some(index)
                                };
                                cx.notify();
                            })),
                    )
                    .child(muted_text(&p, summary))
                    .when(self.kind_menu == Some(index), |this| {
                        this.child(self.kind_list(trigger, index, &action.kind, cx))
                    })
                    .child(self.action_form(trigger, index, action, window, cx)),
            )
            .child(self.row_button(
                format!("up-{}-{index}", trigger.as_str()),
                "↑",
                index > 0,
                Command::MoveAction {
                    trigger,
                    index,
                    delta: -1,
                },
                cx,
            ))
            .child(self.row_button(
                format!("down-{}-{index}", trigger.as_str()),
                "↓",
                index + 1 < count,
                Command::MoveAction {
                    trigger,
                    index,
                    delta: 1,
                },
                cx,
            ))
            .child(self.row_button(
                format!("del-{}-{index}", trigger.as_str()),
                "✕",
                true,
                Command::RemoveAction { trigger, index },
                cx,
            ))
    }

    /// Every kind from the core, one per line; picking one replaces the action
    /// with that kind's defaults.
    fn kind_list(
        &self,
        trigger: Trigger,
        index: usize,
        current: &str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.palette(cx);
        v_flex()
            .rounded_md()
            .border_1()
            .border_color(p.border())
            .bg(p.panel())
            .children(Action::KINDS.iter().map(|(id, label)| {
                let id = *id;
                div()
                    .id(format!("pick-{}-{index}-{id}", trigger.as_str()))
                    .px_2()
                    .py_1()
                    .text_xs()
                    .text_color(if id == current { p.accent() } else { p.text() })
                    .child(*label)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.send(Command::SetAction {
                            trigger,
                            index,
                            action: octopad_core::config::default_action(id),
                        });
                        app.kind_menu = None;
                        cx.notify();
                    }))
            }))
    }

    fn row_button(
        &self,
        id: String,
        label: &'static str,
        enabled: bool,
        command: Command,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.palette(cx);
        div()
            .id(id)
            .w(px(24.))
            .h(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .bg(p.panel())
            .border_1()
            .border_color(p.border())
            .text_xs()
            .text_color(if enabled {
                p.muted()
            } else {
                p.color(p.border)
            })
            .child(label)
            .when(enabled, |this| {
                this.on_click(cx.listener(move |app, _, _, cx| {
                    app.send(command.clone());
                    cx.notify();
                }))
            })
    }

    // ---------------------------------------------------------------- console
    pub(crate) fn page_console(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.palette(cx);
        let lines = self.console.clone();
        let paused = self.console_paused;
        let ports = self.snapshot.usb_ports.clone();
        let selected = self.snapshot.usb_selected.clone();
        if !paused {
            self.console_scroll.scroll_to_bottom();
        }
        let mut chips = Vec::new();
        for name in &ports {
            chips.push(
                self.port_chip(
                    format!("port-{name}"),
                    name.clone(),
                    selected.as_deref() == Some(name.as_str()),
                    Some(name.clone()),
                    cx,
                )
                .into_any_element(),
            );
        }
        v_flex()
            .flex_1()
            .min_h_0()
            .p_4()
            .gap_3()
            .child(
                h_flex()
                    .items_center()
                    .gap_3()
                    .child(div().text_lg().text_color(p.text()).child("Console"))
                    .child(pill(
                        &p,
                        if self.snapshot.serial.connected {
                            p.ok
                        } else {
                            p.muted
                        },
                        &self
                            .snapshot
                            .serial
                            .detail
                            .clone()
                            .unwrap_or_else(|| "No USB port".into()),
                    ))
                    .child(div().flex_1())
                    .child(muted_text(&p, format!("{} lines", lines.len())))
                    .child(self.small_button(
                        "console-pause",
                        if paused { "Resume" } else { "Pause" },
                        cx,
                        |app, cx| {
                            app.console_paused = !app.console_paused;
                            cx.notify();
                        },
                    ))
                    .child(self.small_button("console-copy", "Copy", cx, |app, cx| {
                        let text = app
                            .console
                            .iter()
                            .map(|(_, line)| line.as_str())
                            .collect::<Vec<_>>()
                            .join("\n");
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }))
                    .child(self.small_button("console-clear", "Clear", cx, |app, cx| {
                        app.console.clear();
                        cx.notify();
                    })),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(muted_text(&p, "USB port"))
                    .child(self.port_chip("port-any", "Any".into(), selected.is_none(), None, cx))
                    .children(chips),
            )
            .child(
                v_flex()
                    .id("console-log")
                    .track_scroll(&self.console_scroll)
                    .flex_1()
                    .min_h_0()
                    .p_3()
                    .gap_1()
                    .rounded_lg()
                    .bg(p.panel())
                    .border_1()
                    .border_color(p.border())
                    .overflow_y_scroll()
                    .children(lines.iter().map(|(direction, line)| {
                        let colour = match direction {
                            Direction::In => p.text,
                            Direction::Out => p.accent,
                            Direction::Info => p.muted,
                        };
                        div()
                            .text_xs()
                            .text_color(p.color(colour))
                            .child(line.clone())
                    })),
            )
            .child(
                div()
                    .on_key_down(cx.listener(|app, event: &KeyDownEvent, window, cx| {
                        match event.keystroke.key.as_str() {
                            "up" => app.recall_history(true, window, cx),
                            "down" => app.recall_history(false, window, cx),
                            _ => {}
                        }
                    }))
                    .child(Input::new(&self.command_input)),
            )
    }

    fn small_button(
        &self,
        id: impl Into<ElementId>,
        label: &'static str,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        let p = self.palette(cx);
        div()
            .id(id)
            .h(px(24.))
            .px_2()
            .flex()
            .items_center()
            .rounded_md()
            .bg(p.card())
            .text_color(p.text())
            .border_1()
            .border_color(p.border())
            .text_xs()
            .child(label)
            .on_click(cx.listener(move |app, _, _, cx| on_click(app, cx)))
    }

    fn port_chip(
        &self,
        id: impl Into<ElementId>,
        label: String,
        active: bool,
        port: Option<String>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.palette(cx);
        div()
            .id(id)
            .h(px(24.))
            .px_2()
            .flex()
            .items_center()
            .rounded_md()
            .bg(p.card())
            .text_color(p.text())
            .border_1()
            .border_color(if active { p.accent() } else { p.border() })
            .text_xs()
            .child(label)
            .on_click(cx.listener(move |app, _, _, cx| {
                app.send(Command::SelectUsbPort { name: port.clone() });
                cx.notify();
            }))
    }

    // --------------------------------------------------------------- profiles
    pub(crate) fn page_profiles(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.palette(cx);
        let snapshot = self.snapshot.clone();

        v_flex()
            .id("profiles-page")
            .flex_1()
            .min_h_0()
            .p_4()
            .gap_3()
            .overflow_y_scroll()
            .child(div().text_lg().text_color(p.text()).child("Profiles"))
            .child(
                h_flex()
                    .gap_3()
                    .items_start()
                    .child(
                        card(&p)
                            .flex_1()
                            .child(div().text_sm().child("Built-in presets"))
                            .children(octopad_core::config::BUILT_IN_PRESETS.iter().map(
                                |(id, name, description)| {
                                    self.preset_row(
                                        id.to_string(),
                                        name.to_string(),
                                        description.to_string(),
                                        None,
                                        cx,
                                    )
                                    .into_any_element()
                                },
                            )),
                    )
                    .child(
                        card(&p)
                            .flex_1()
                            .child(div().text_sm().child("Your presets"))
                            .when(snapshot.user_presets.is_empty(), |this| {
                                this.child(muted_text(&p, "No saved presets yet."))
                            })
                            .children(snapshot.user_presets.iter().map(|name| {
                                self.preset_row(
                                    name.clone(),
                                    name.clone(),
                                    "Saved on this machine".into(),
                                    Some(name.clone()),
                                    cx,
                                )
                                .into_any_element()
                            })),
                    ),
            )
            .child(
                card(&p)
                    .child(div().text_sm().child("Save as preset"))
                    .child(muted_text(
                        &p,
                        "Keep the current buttons as a named preset on this machine.",
                    ))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().flex_1().child(Input::new(&self.preset_input)))
                            .child(self.small_button("preset-new", "Create new", cx, |app, cx| {
                                let name = app.preset_input.read(cx).value().trim().to_string();
                                if name.is_empty() {
                                    app.message =
                                        Some((Level::Error, "Give the preset a name.".into()));
                                } else {
                                    app.send(Command::SavePreset {
                                        name,
                                        overwrite: false,
                                    });
                                }
                                cx.notify();
                            }))
                            .when(snapshot.active_preset.is_some(), |this| {
                                this.child(self.small_button(
                                    "preset-overwrite",
                                    "Overwrite active",
                                    cx,
                                    |app, cx| {
                                        app.send(Command::SavePreset {
                                            name: String::new(),
                                            overwrite: true,
                                        });
                                        cx.notify();
                                    },
                                ))
                            }),
                    ),
            )
            .child(
                card(&p)
                    .child(div().text_sm().child("Profile"))
                    .child(muted_text(
                        &p,
                        "Save keeps the current buttons in config.json; Reset restores the factory layout.",
                    ))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .id("reset")
                                    .h(px(28.))
                                    .px_3()
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .bg(p.card())
                                    .text_color(p.text())
                                    .border_1()
                                    .border_color(p.border())
                                    .text_sm()
                                    .child("Reset to default")
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.request(crate::app::Pending::Reset, cx);
                                    })),
                            )
                            .child(
                                div()
                                    .id("import")
                                    .h(px(28.))
                                    .px_3()
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .bg(p.card())
                                    .text_color(p.text())
                                    .border_1()
                                    .border_color(p.border())
                                    .text_sm()
                                    .child("Import…")
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.pick_profile_to_import(cx);
                                    })),
                            )
                            .child(
                                div()
                                    .id("export")
                                    .h(px(28.))
                                    .px_3()
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .bg(p.card())
                                    .text_color(p.text())
                                    .border_1()
                                    .border_color(p.border())
                                    .text_sm()
                                    .child("Export…")
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.pick_profile_to_export(cx);
                                    })),
                            )
                            .child(self.action_button(
                                "save-profile",
                                "Save",
                                true,
                                Command::Save,
                                cx,
                            )),
                    ),
            )
    }

    fn preset_row(
        &self,
        id: String,
        name: String,
        description: String,
        user_preset: Option<String>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.palette(cx);
        let active = self.snapshot.active_preset.as_deref() == user_preset.as_deref()
            && user_preset.is_some();
        let modified = active && self.snapshot.preset_modified;
        h_flex()
            .items_center()
            .gap_2()
            .p_2()
            .rounded_md()
            .bg(p.panel())
            .border_1()
            .border_color(if active { p.accent() } else { p.border() })
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().text_sm().text_color(p.text()).child(name))
                            .when(active, |this| {
                                this.child(pill(
                                    &p,
                                    if modified { p.warn } else { p.ok },
                                    if modified { "Modified" } else { "Active" },
                                ))
                            }),
                    )
                    .child(muted_text(&p, description)),
            )
            .child(self.small_button(format!("apply-{id}"), "Apply", cx, {
                let user_preset = user_preset.clone();
                let id = id.clone();
                move |app, cx| {
                    let pending = match &user_preset {
                        Some(name) => crate::app::Pending::ApplyUser(name.clone()),
                        None => crate::app::Pending::ApplyBuiltIn(id.clone()),
                    };
                    app.request(pending, cx);
                }
            }))
            .when(user_preset.is_some(), |this| {
                let name = user_preset.clone().unwrap_or_default();
                this.child(self.small_button(
                    format!("delete-{name}"),
                    "Delete",
                    cx,
                    move |app, cx| app.request(crate::app::Pending::DeleteUser(name.clone()), cx),
                ))
            })
    }

    fn action_button(
        &self,
        id: impl Into<ElementId>,
        label: &'static str,
        primary: bool,
        command: Command,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.palette(cx);
        div()
            .id(id)
            .h(px(28.))
            .px_3()
            .flex()
            .items_center()
            .rounded_md()
            .bg(if primary { p.accent() } else { p.card() })
            .text_color(if primary {
                p.color(p.accent_fg)
            } else {
                p.text()
            })
            .border_1()
            .border_color(p.border())
            .text_sm()
            .child(label)
            .on_click(cx.listener(move |app, _, _, cx| {
                app.send(command.clone());
                cx.notify();
            }))
    }

    // --------------------------------------------------------------- settings
    pub(crate) fn page_settings(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.palette(cx);
        let config = &self.snapshot.config;

        v_flex()
            .id("settings-page")
            .flex_1()
            .min_h_0()
            .p_4()
            .gap_3()
            .overflow_y_scroll()
            .child(div().text_lg().text_color(p.text()).child("Settings"))
            .child(
                card(&p)
                    .child(div().text_sm().child("Timings"))
                    .child(muted_text(
                        &p,
                        "Sent to the pad; the firmware treats these as authoritative.",
                    ))
                    .child(self.timing_row(
                        "Debounce",
                        TimingField::DebounceMs,
                        config.debounce_ms,
                        5,
                        1,
                        cx,
                    ))
                    .child(self.timing_row(
                        "Click window",
                        TimingField::ClickTimeoutMs,
                        config.click_timeout_ms,
                        10,
                        10,
                        cx,
                    ))
                    .child(self.timing_row(
                        "Hold threshold",
                        TimingField::HoldTimeoutMs,
                        config.hold_timeout_ms,
                        10,
                        10,
                        cx,
                    )),
            )
            .child(
                card(&p)
                    .child(div().text_sm().child("Connection"))
                    .child(muted_text(
                        &p,
                        "Only the active link runs actions, so a press cannot fire twice when USB and Bluetooth are both connected.",
                    ))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(muted_text(&p, "Input link"))
                            .child(div().flex_1())
                            .child(self.link_segment(InputLinkPolicy::Auto, cx))
                            .child(self.link_segment(InputLinkPolicy::Wired, cx))
                            .child(self.link_segment(InputLinkPolicy::Bluetooth, cx)),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(muted_text(&p, "Active input"))
                            .child(div().flex_1())
                            .child(pill(
                                &p,
                                if self.snapshot.links.active.is_some() { p.ok } else { p.muted },
                                &self
                                    .snapshot
                                    .links
                                    .active
                                    .map(|link| link.label().to_string())
                                    .unwrap_or_else(|| "None".into()),
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(self.action_button(
                                "release-usb",
                                "Release USB",
                                false,
                                Command::ReleaseUsb,
                                cx,
                            ))
                            .child(self.action_button(
                                "reconnect-usb",
                                "Reconnect USB",
                                false,
                                Command::ReconnectUsb,
                                cx,
                            ))
                            .child(self.action_button(
                                "sync-actions",
                                "Sync actions to pad",
                                false,
                                Command::SyncFirmwareActions,
                                cx,
                            )),
                    ),
            )
            .child(
                card(&p)
                    .child(div().text_sm().child("Home Assistant"))
                    .child(muted_text(
                        &p,
                        "The token is stored in ha_config.json only, never in the profile.",
                    ))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(muted_text(&p, "Status"))
                            .child(div().flex_1())
                            .child({
                                let (health, text) = crate::tray::ha_label(&self.snapshot.ha);
                                let colour = match health {
                                    crate::tray::HaHealth::Connected => p.ok,
                                    crate::tray::HaHealth::Checking => p.warn,
                                    crate::tray::HaHealth::Disconnected => p.err,
                                    crate::tray::HaHealth::NotConfigured => p.muted,
                                };
                                pill(&p, colour, text)
                            }),
                    )
                    .child(muted_text(&p, &self.snapshot.ha.message))
                    .child(muted_text(&p, "URL"))
                    .child(Input::new(&self.ha_url_input))
                    .child(muted_text(&p, "Long-lived access token"))
                    .child(Input::new(&self.ha_token_input))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(self.small_button("ha-save", "Save and test", cx, |app, cx| {
                                let url = app.ha_url_input.read(cx).value().to_string();
                                let token = app.ha_token_input.read(cx).value().to_string();
                                app.send(Command::SetHaCredentials { url, token });
                                cx.notify();
                            }))
                            .child(self.action_button(
                                "ha-test",
                                "Test connection",
                                false,
                                Command::TestHaConnection,
                                cx,
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(muted_text(
                                &p,
                                &format!(
                                    "{} entities ({})",
                                    self.snapshot.ha.entity_count, self.snapshot.ha.entity_source
                                ),
                            ))
                            .child(div().flex_1())
                            .child(self.action_button(
                                "ha-reload",
                                "Reload entities",
                                false,
                                Command::ReloadEntities { force: true },
                                cx,
                            )),
                    ),
            )
            .child(
                card(&p)
                    .child(div().text_sm().child("Host keymap"))
                    .child(muted_text(
                        &p,
                        "The pad keeps two keymaps, one per paired machine. Choose which one this machine owns.",
                    ))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(self.host_segment(0, cx))
                            .child(self.host_segment(1, cx)),
                    ),
            )
            .child(
                card(&p)
                    .child(div().text_sm().child("Device"))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(muted_text(&p, "Name"))
                            .child(div().flex_1())
                            .child(
                                div()
                                    .text_sm()
                                    .child(self.snapshot.device.name.clone().unwrap_or_else(|| "—".into())),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(muted_text(&p, "Firmware"))
                            .child(div().flex_1())
                            .child(
                                div().text_sm().child(
                                    self.snapshot
                                        .device
                                        .firmware_version
                                        .clone()
                                        .unwrap_or_else(|| "—".into()),
                                ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(muted_text(&p, "Pad host"))
                            .child(div().flex_1())
                            .child(div().text_sm().child(
                                self.snapshot
                                    .device
                                    .active_host
                                    .map_or_else(|| "—".to_string(), |host| format!("Host {host}")),
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(muted_text(&p, "Pad mode"))
                            .child(div().flex_1())
                            .child(match self.snapshot.device.app_attached {
                                Some(true) => pill(&p, p.ok, "Controlled by this app"),
                                Some(false) => pill(&p, p.warn, "Standalone (app not heard)"),
                                None => pill(&p, p.muted, "Unknown"),
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(muted_text(&p, "Standalone actions"))
                            .child(div().flex_1())
                            .child(match self.snapshot.pad_synced {
                                Some(true) => pill(&p, p.ok, "On the pad"),
                                Some(false) => pill(&p, p.warn, "Not synced"),
                                None => pill(&p, p.muted, "Unknown"),
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().flex_1().child(Input::new(&self.rename_input)))
                            .child(self.small_button("rename-device", "Rename", cx, |app, cx| {
                                let name = app.rename_input.read(cx).value().trim().to_string();
                                if !(1..=24).contains(&name.chars().count()) {
                                    app.message =
                                        Some((Level::Error, "Name must be 1-24 characters.".into()));
                                } else if app.snapshot.serial.connected || app.snapshot.ble.connected {
                                    app.message =
                                        Some((Level::Success, format!("Renaming the device to \"{name}\".")));
                                    app.send(Command::RenameDevice { name });
                                } else {
                                    app.message = Some((
                                        Level::Error,
                                        "Connect the macropad (USB or Bluetooth) to rename it.".into(),
                                    ));
                                }
                                cx.notify();
                            })),
                    )
                    .child(self.small_button(
                        "switch-host",
                        "Switch the pad to the next host",
                        cx,
                        |app, cx| {
                            if app.snapshot.serial.connected || app.snapshot.ble.connected {
                                app.message = Some((
                                    Level::Success,
                                    "Switching the pad to the next host.".into(),
                                ));
                                app.send(Command::SendCommand {
                                    line: "HOST:NEXT".into(),
                                });
                            } else {
                                app.message =
                                    Some((Level::Error, "Connect the pad to switch hosts.".into()));
                            }
                            cx.notify();
                        },
                    )),
            )
            .child(
                card(&p)
                    .child(div().text_sm().child("About OctoPad"))
                    .child(muted_text(
                        &p,
                        &format!(
                            "OctoPad v{} (Rust). Native app for an 8-key macropad with Home Assistant and local actions. MIT License - SamVivan and the OctoPad contributors.",
                            self.snapshot.app_version
                        ),
                    )),
            )
    }

    fn timing_row(
        &self,
        label: &'static str,
        field: TimingField,
        value: u32,
        step: u32,
        minimum: u32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.palette(cx);
        h_flex()
            .gap_2()
            .items_center()
            .child(div().w(px(150.)).text_sm().child(label))
            .child(
                div()
                    .w(px(70.))
                    .text_sm()
                    .text_color(p.text())
                    .child(format!("{value} ms")),
            )
            .child(div().flex_1())
            .child(self.action_button(
                format!("{field:?}-minus"),
                "−",
                false,
                Command::SetTiming {
                    field,
                    value: value.saturating_sub(step).max(minimum),
                },
                cx,
            ))
            .child(self.action_button(
                format!("{field:?}-plus"),
                "+",
                false,
                Command::SetTiming {
                    field,
                    value: value + step,
                },
                cx,
            ))
    }

    fn link_segment(&self, policy: InputLinkPolicy, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let selected = self.snapshot.links.policy == policy;
        div()
            .id(format!("policy-{}", policy.as_str()))
            .h(px(26.))
            .px_3()
            .flex()
            .items_center()
            .rounded_md()
            .bg(if selected { p.accent() } else { p.card() })
            .text_color(if selected {
                p.color(p.accent_fg)
            } else {
                p.muted()
            })
            .border_1()
            .border_color(p.border())
            .text_xs()
            .child(title_case(policy.as_str()))
            .on_click(cx.listener(move |app, _, _, cx| {
                app.send(Command::SetInputLink { policy });
                cx.notify();
            }))
    }

    fn host_segment(&self, slot: u8, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let selected = self.snapshot.config.host_slot == slot;
        div()
            .id(("host", slot as usize))
            .h(px(30.))
            .px_4()
            .flex()
            .items_center()
            .rounded_md()
            .bg(if selected { p.accent() } else { p.card() })
            .text_color(if selected {
                p.color(p.accent_fg)
            } else {
                p.muted()
            })
            .border_1()
            .border_color(p.border())
            .text_sm()
            .child(format!("Host {}", slot + 1))
            .on_click(cx.listener(move |app, _, _, cx| {
                app.send(Command::SetHostSlot { slot });
                cx.notify();
            }))
    }

    // ---------------------------------------------------------------- updates
    pub(crate) fn page_updates(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.palette(cx);
        let updates = &self.snapshot.updates;
        let busy = matches!(
            updates.phase.as_str(),
            "checking" | "downloading" | "installing"
        );
        let app_ready = updates.app_version.is_some() && !busy;
        let firmware_ready = updates.firmware_version.is_some() && !busy;
        let status_colour = match updates.phase.as_str() {
            "error" => p.err,
            "available" | "done" => p.ok,
            _ => p.muted,
        };
        let row = |label: &'static str, value: String| {
            h_flex()
                .gap_2()
                .child(muted_text(&p, label))
                .child(div().flex_1())
                .child(div().text_sm().child(value))
        };
        let offered = |version: &Option<String>| match version {
            Some(v) => format!("v{v} available"),
            None => "up to date".to_string(),
        };
        let mut actions = h_flex().gap_2().child(self.action_button(
            "check-updates",
            "Check for updates",
            !busy,
            Command::CheckUpdates,
            cx,
        ));
        if app_ready {
            actions = actions.child(self.action_button(
                "install-app",
                "Install app update",
                true,
                Command::InstallAppUpdate,
                cx,
            ));
        }
        if firmware_ready {
            actions = actions
                .child(self.action_button(
                    "install-firmware-ble",
                    "Update pad (Bluetooth)",
                    false,
                    Command::InstallFirmware {
                        transport: octopad_core::FirmwareTransport::Ble,
                    },
                    cx,
                ))
                .child(self.action_button(
                    "install-firmware-usb",
                    "Flash pad (USB)",
                    false,
                    Command::InstallFirmware {
                        transport: octopad_core::FirmwareTransport::Usb,
                    },
                    cx,
                ));
        }
        if matches!(updates.phase.as_str(), "downloading" | "installing") {
            actions = actions.child(self.action_button(
                "cancel-update",
                "Cancel",
                false,
                Command::CancelUpdate,
                cx,
            ));
        }
        let progress = (updates.progress.clamp(0.0, 1.0) * 100.0) as u32;
        let notes = updates.notes_url.clone();
        v_flex()
            .flex_1()
            .min_h_0()
            .p_4()
            .gap_3()
            .child(div().text_lg().text_color(p.text()).child("Updates"))
            .child(
                card(&p)
                    .child(row("Application", format!("v{}", self.snapshot.app_version)))
                    .child(row("App update", offered(&updates.app_version)))
                    .child(row(
                        "Pad firmware",
                        self.snapshot
                            .device
                            .firmware_version
                            .clone()
                            .unwrap_or_else(|| "not connected".into()),
                    ))
                    .child(row("Firmware update", offered(&updates.firmware_version)))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(muted_text(&p, "Status"))
                            .child(div().flex_1())
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(p.color(status_colour))
                                    .child(if updates.message.is_empty() {
                                        updates.phase.clone()
                                    } else {
                                        updates.message.clone()
                                    }),
                            ),
                    )
                    .when(busy && updates.phase != "checking", |card| {
                        card.child(muted_text(&p, format!("{progress}%")))
                    })
                    .child(actions)
                    .children(notes.map(|url| {
                        div()
                            .id("release-notes")
                            .text_xs()
                            .text_color(p.accent())
                            .child("Release notes")
                            .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url)))
                    })),
            )
            .child(muted_text(
                &p,
                "Updates come from the signed release feed; a download is installed only when its size and checksum match.",
            ))
    }
}
