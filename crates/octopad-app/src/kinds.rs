//! Choosing what kind of action a row is: a searchable list in groups, shown
//! in the row itself.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::*;
use octopad_core::config::default_action;
use octopad_core::{Action, Command, Trigger};

use crate::app::{OctoPadApp, WhenExt};
use crate::pages::muted_text;

/// Kind id and what it is for, in one line.
type KindHint = (&'static str, &'static str);

/// Every kind a new action can be. `mode_toggle` is left out on purpose: the
/// pad's firmware owns the layer, so such an action does nothing. Profiles
/// that have one still show it.
const GROUPS: [(&str, &[KindHint]); 6] = [
    (
        "Keyboard",
        &[
            ("shortcut", "Press a key combination"),
            ("text", "Type a saved text"),
            (
                "clipboard_paste",
                "Paste long, multiline or emoji text via clipboard",
            ),
        ],
    ),
    (
        "Apps and system",
        &[
            ("launch_app", "Focus or open a program"),
            ("monitor_input", "Switch monitor input (DDC/CI)"),
            (
                "monitor_brightness",
                "Adjust monitor brightness or contrast (DDC/CI)",
            ),
            (
                "system_action",
                "Lock, screenshot, terminal, mute microphone",
            ),
            ("bash_script", "Run a command in the background"),
        ],
    ),
    (
        "Audio and media",
        &[
            ("media", "Play, skip, volume"),
            ("audio_output", "Switch between speakers and headphones"),
        ],
    ),
    (
        "Web and automation",
        &[
            ("open_url", "Open a website or app link (obsidian://, ...)"),
            ("http_request", "Call n8n, Discord, Slack, WLED or APIs"),
        ],
    ),
    (
        "Home Assistant",
        &[
            ("home_assistant", "Control a light, switch or scene"),
            ("ha_webhook", "Call a webhook URL"),
        ],
    ),
    (
        "Pad and order",
        &[
            ("delay", "Pause before the next action"),
            ("host_switch", "Move the pad to another computer"),
        ],
    ),
];

pub(crate) fn kind_colour(kind: &str, dark: bool) -> u32 {
    match kind {
        "monitor_brightness" | "monitor_input" => {
            if dark {
                0xfbbf24
            } else {
                0xd97706
            }
        }
        "open_url" => {
            if dark {
                0x38bdf8
            } else {
                0x0284c7
            }
        }
        "http_request" | "ha_webhook" => {
            if dark {
                0x8b7bff
            } else {
                0x6355e8
            }
        }
        "clipboard_paste" | "text" | "shortcut" => {
            if dark {
                0x34d399
            } else {
                0x059669
            }
        }
        "home_assistant" => {
            if dark {
                0x22d3ee
            } else {
                0x0891b2
            }
        }
        "media" | "audio_output" => {
            if dark {
                0xfb7185
            } else {
                0xe11d48
            }
        }
        "launch_app" | "system_action" | "bash_script" => {
            if dark {
                0xa78bfa
            } else {
                0x7c3aed
            }
        }
        "mode_toggle" | "host_switch" | "delay" => {
            if dark {
                0x94a3b8
            } else {
                0x475569
            }
        }
        _ => {
            if dark {
                0x64748b
            } else {
                0x94a3b8
            }
        }
    }
}

pub(crate) fn kind_icon(kind: &str) -> IconName {
    match kind {
        "shortcut" => IconName::Keyboard,
        "text" => IconName::Type,
        "clipboard_paste" => IconName::ClipboardPaste,
        "launch_app" => IconName::AppWindow,
        "open_url" => IconName::Globe,
        "system_action" => IconName::Power,
        "bash_script" => IconName::SquareTerminal,
        "media" => IconName::Music,
        "audio_output" => IconName::Volume2,
        "monitor_input" => IconName::Monitor,
        "monitor_brightness" => IconName::SunMedium,
        "home_assistant" => IconName::House,
        "ha_webhook" => IconName::Webhook,
        "http_request" => IconName::Send,
        "delay" => IconName::Timer,
        "mode_toggle" => IconName::Layers,
        "host_switch" => IconName::MonitorSmartphone,
        _ => IconName::Zap,
    }
}

/// The groups with the kinds that contain every word of `query` in their
/// name, hint or group, ignoring case. Groups with none are left out.
fn matching(query: &str) -> Vec<(&'static str, Vec<KindHint>)> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    GROUPS
        .iter()
        .map(|(group, kinds)| {
            let found = kinds
                .iter()
                .filter(|(kind, hint)| {
                    let name = Action::label_for_kind(kind);
                    let text = format!("{name} {hint} {group}").to_lowercase();
                    words.iter().all(|word| text.contains(word.as_str()))
                })
                .copied()
                .collect::<Vec<_>>();
            (*group, found)
        })
        .filter(|(_, found)| !found.is_empty())
        .collect()
}

impl OctoPadApp {
    /// The row of `trigger` that shows the list: the one the user asked for,
    /// else the first empty one. Only one, because there is one search box.
    pub(crate) fn picker_row(&self, trigger: Trigger) -> Option<usize> {
        if let Some((_, index)) = self.picking.filter(|(at, _)| *at == trigger) {
            return Some(index);
        }
        self.snapshot
            .active_button
            .actions(trigger)
            .iter()
            .position(Action::is_none)
    }

    /// Show the list for the action at `(trigger, index)`, ready to type in.
    pub(crate) fn pick_kind(
        &mut self,
        trigger: Trigger,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.picking = Some((trigger, index));
        // An open form above would push the picker out of view.
        self.open_row = None;
        self.recording = None;
        self.kind_filter.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn choose_kind(
        &mut self,
        trigger: Trigger,
        index: usize,
        kind: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let same = self
            .snapshot
            .active_button
            .actions(trigger)
            .get(index)
            .is_some_and(|action| action.is(kind));
        // Choosing the kind it already is must not empty it.
        if !same {
            self.send(Command::SetAction {
                trigger,
                index,
                action: default_action(kind),
            });
        }
        self.picking = None;
        self.open_row = Some((trigger, index));
        self.kind_filter
            .update(cx, |input, cx| input.set_value("", window, cx));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Enter in the search box takes the first match.
    pub(crate) fn choose_first_kind(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.kind_filter.read(cx).value().to_string();
        let first = matching(&query)
            .first()
            .and_then(|(_, kinds)| kinds.first().copied());
        if let Some(index) = self.picker_row(self.trigger_tab)
            && let Some((kind, _)) = first
        {
            self.choose_kind(self.trigger_tab, index, kind, window, cx);
        }
    }

    pub(crate) fn kind_picker(
        &self,
        trigger: Trigger,
        index: usize,
        action: &Action,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette(cx);
        let query = self.kind_filter.read(cx).value().to_string();
        let groups = matching(&query);
        let nothing = groups.is_empty();
        let mut list = v_flex().gap_1();
        for (group, kinds) in groups {
            list = list.child(
                div()
                    .pt_1()
                    .text_xs()
                    .text_color(p.muted())
                    .child(group.to_string()),
            );
            for (kind, hint) in kinds {
                let current = action.is(kind);
                let cat = kind_colour(kind, p.dark);
                let cat_hsla: Hsla = rgb(cat).into();
                list = list.child(
                    Button::new(format!("pick-{}-{index}-{kind}", trigger.as_str()))
                        .ghost()
                        .w_full()
                        .h(px(44.))
                        .px_2()
                        .justify_start()
                        .child(
                            h_flex()
                                .w_full()
                                .gap_3()
                                .items_center()
                                .child(
                                    div()
                                        .size(px(28.))
                                        .flex_none()
                                        .rounded_md()
                                        .bg(Hsla {
                                            a: if p.dark { 0.16 } else { 0.12 },
                                            ..cat_hsla
                                        })
                                        .when(current, |this| {
                                            this.border_1().border_color(Hsla {
                                                a: if p.dark { 0.45 } else { 0.35 },
                                                ..cat_hsla
                                            })
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            Icon::new(kind_icon(kind))
                                                .size(px(15.))
                                                .text_color(rgb(cat)),
                                        ),
                                )
                                .child(
                                    v_flex()
                                        .items_start()
                                        .child(
                                            div()
                                                .text_sm()
                                                .text_color(p.text())
                                                .child(Action::label_for_kind(kind)),
                                        )
                                        .child(muted_text(&p, hint)),
                                ),
                        )
                        .on_click(cx.listener(move |app, _, window, cx| {
                            app.choose_kind(trigger, index, kind, window, cx);
                        })),
                );
            }
        }
        v_flex()
            .gap_2()
            .child(Input::new(&self.kind_filter).small())
            .child(list)
            .when(nothing, |this| {
                this.child(muted_text(&p, "No action matches. Try another word."))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(query: &str) -> Vec<&'static str> {
        matching(query)
            .into_iter()
            .flat_map(|(_, kinds)| kinds)
            .map(|(kind, _)| kind)
            .collect()
    }

    // `use super::*` brings in gpui's own `test` attribute; ask for std's.
    #[::core::prelude::v1::test]
    fn the_list_offers_every_kind_that_does_something() {
        let mut offered = ids("");
        let mut known: Vec<&str> = Action::KINDS
            .iter()
            .map(|(kind, _)| *kind)
            .filter(|kind| !matches!(*kind, "none" | "mode_toggle"))
            .collect();
        offered.sort();
        known.sort();
        assert_eq!(offered, known);
    }

    #[::core::prelude::v1::test]
    fn a_kind_is_found_by_its_name_its_use_or_its_group() {
        assert_eq!(ids("SHORTCUT"), ["shortcut"]);
        assert_eq!(ids("headphones"), ["audio_output"]);
        assert_eq!(ids("home assistant"), ["home_assistant", "ha_webhook"]);
        assert_eq!(ids("brightness"), ["monitor_brightness"]);
        assert_eq!(ids("discord"), ["http_request"]);
        assert_eq!(ids("clipboard"), ["clipboard_paste"]);
        assert_eq!(ids("obsidian"), ["open_url"]);
        assert!(ids("nothing like this").is_empty());
    }
}
