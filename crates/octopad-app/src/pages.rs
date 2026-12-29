//! Page bodies. Every value comes from the snapshot; every interaction is a
//! [`Command`] sent to the core.

use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tab::TabBar;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    Disableable as _, Icon, IconName, Sizable as _, h_flex, v_flex, window_corner_radii,
};
use gpui_kit::*;
use octopad_core::{
    Action, Command, Direction, InputLinkPolicy, Level, ModeId, MonitorAutoTrigger, ThemePref,
    TimingField, Trigger,
};

use crate::app::{OctoPadApp, WhenExt, pill, title_case};
use crate::theme::Palette;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Buttons,
    Profiles,
    Integrations,
    Settings,
}

/// The parts of the Integrations page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntegrationsTab {
    Monitor,
    HomeAssistant,
}

impl IntegrationsTab {
    const ALL: [Self; 2] = [Self::Monitor, Self::HomeAssistant];

    fn label(self) -> &'static str {
        match self {
            Self::Monitor => "Monitor & Display",
            Self::HomeAssistant => "Home Assistant",
        }
    }
}

/// The parts of the Settings page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsTab {
    General,
    Pad,
    Updates,
    Console,
}

impl SettingsTab {
    const ALL: [Self; 4] = [Self::General, Self::Pad, Self::Updates, Self::Console];

    fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Pad => "Pad",
            Self::Updates => "Updates",
            Self::Console => "Console",
        }
    }
}

fn card(p: &Palette) -> Div {
    v_flex()
        .bg(p.card())
        .border_1()
        .border_color(p.border())
        .rounded_xl()
        .shadow(p.raised(5.))
        .p_4()
        .gap_3()
}

/// The scrolling column of one settings tab.
fn settings_body(id: &'static str) -> gpui_kit::component::scroll::Scrollable<Stateful<Div>> {
    v_flex()
        .id(id)
        .flex_1()
        .min_h_0()
        .p_4()
        .gap_3()
        .overflow_y_scrollbar()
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
    action.summary()
}

/// A key being dragged onto another one, and the label that follows the mouse.
#[derive(Clone)]
struct DraggedKey {
    index: u8,
    label: SharedString,
}

impl Render for DraggedKey {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_2()
            .rounded_lg()
            .bg(rgb(0xf0f0f5))
            .text_sm()
            .text_color(rgb(0x1f2027))
            .child(format!("B{}  {}", self.index + 1, self.label))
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
                // The key grid scrolls on a short window instead of clipping.
                div().flex_1().min_w_0().h_full().child(
                    v_flex()
                        .id("buttons-page")
                        .size_full()
                        .p_4()
                        .gap_3()
                        .overflow_y_scrollbar()
                        .child(self.mode_switch(cx))
                        .child(self.key_grid(cx))
                        .child(self.trigger_legend_bar(cx))
                        .when(!self.snapshot.welcome_dismissed, |this| {
                            this.child(self.welcome_card(cx))
                        })
                        .child(self.feature_discovery_section(cx)),
                ),
            )
            .child(self.inspector(window, cx))
    }
    fn mode_switch(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.snapshot.mode_index;
        h_flex()
            .gap_2()
            .items_center()
            .child(
                TabBar::new("modes")
                    .segmented()
                    .selected_index(active as usize)
                    .on_click(cx.listener(|app, index: &usize, _, cx| {
                        app.send(Command::SetMode {
                            index: *index as u8,
                        });
                        cx.notify();
                    }))
                    .children(["Desktop", "Home Assistant"]),
            )
            .child(self.follow_control(cx))
            .child(div().flex_1())
            .child(self.pick_button(cx))
    }

    /// Whether the shown layer follows the pad. Picking the other layer stops
    /// that (see `SetMode`), so say so and offer the way back.
    fn follow_control(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette(cx);
        let follow = self.snapshot.follow_pad;
        let away = self
            .snapshot
            .device
            .pad_mode
            .filter(|mode| mode.index() != self.snapshot.mode_index as usize);
        let Some(mode) = away else {
            return Button::new("follow-pad")
                .small()
                .ghost()
                .label(if follow {
                    "Follows the pad"
                } else {
                    "Does not follow the pad"
                })
                .tooltip(if follow {
                    "This view switches layer together with the pad. Click to stop."
                } else {
                    "Click to switch layer here together with the pad."
                })
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.send(Command::SetFollowPad { follow: !follow });
                    cx.notify();
                }))
                .into_any_element();
        };
        let name = match mode {
            ModeId::Desktop => "Desktop",
            ModeId::Ha => "Home Assistant",
        };
        h_flex()
            .gap_2()
            .items_center()
            .child(pill(&p, p.warn, &format!("The pad is on {name}")))
            .child(
                self.small_button("follow-back", "Back to the pad", cx, |app, cx| {
                    app.send(Command::SetFollowPad { follow: true });
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    /// Find a key by pressing it on the pad instead of looking for it here.
    fn pick_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.snapshot.pick_mode;
        let live = self.snapshot.serial.connected || self.snapshot.ble.connected;
        let button = Button::new("pick-mode")
            .small()
            .icon(gpui_kit::assets::IconName::MousePointerClick)
            .label(if on {
                "Press a key on the pad… (done)"
            } else {
                "Find a key"
            })
            .tooltip(if on {
                "The pad's keys only select here. Click when you are done."
            } else if live {
                "Press a key on the pad to edit it. Its action does not run."
            } else {
                "Connect the pad first"
            })
            .disabled(!live && !on)
            .on_click(cx.listener(move |app, _, _, cx| {
                app.send(Command::SetPickMode { on: !on });
                cx.notify();
            }));
        if on {
            button.primary()
        } else {
            button.outline()
        }
    }

    /// Hardware Mirror: the keys sit in a black chassis like the real pad.
    fn key_grid(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let live = self.snapshot.serial.connected || self.snapshot.ble.connected;
        v_flex()
            .gap_4()
            .p_5()
            .w_full()
            .max_w(px(820.))
            .rounded(px(26.))
            .bg(rgb(0x0b0b0f))
            .border_2()
            .border_color(rgb(0x1f2027))
            .shadow(p.raised(10.))
            .child(
                // The status bar on the pad's top edge.
                div().h(px(8.)).rounded_full().mx_2().bg(if live {
                    p.color(p.ok)
                } else {
                    rgb(0x34353d)
                }),
            )
            .children((0..2).map(|row| {
                h_flex().w_full().gap_4().children((0..4).map(|column| {
                    let index = row * 4 + column;
                    self.key_card(index, cx).into_any_element()
                }))
            }))
    }

    fn ha_status(
        &self,
        button: &octopad_core::config::Button,
    ) -> Option<(String, octopad_core::ha::entities::HaTone)> {
        if !self.snapshot.ha.configured {
            return None;
        }
        let action = button.first_action()?;
        if !matches!(action.kind.as_str(), "home_assistant" | "ha_service") {
            return None;
        }
        let entity_id = match action.str_field("entityId") {
            "" => action.str_field("entity_id"),
            id => id,
        };
        if entity_id.is_empty() {
            return None;
        }
        let entity = self.snapshot.ha.entity(entity_id)?;
        let status = octopad_core::ha::entities::status_text(entity)?;
        let tone = octopad_core::ha::entities::tone(entity);
        Some((status, tone))
    }

    fn key_card(&self, index: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let selected = self.snapshot.selected_button as usize == index;
        let lit = self.key_lit(index);
        let button = self
            .snapshot
            .config
            .button(self.snapshot.mode_index as usize, index)
            .cloned()
            .unwrap_or_default();
        let triggers = [Trigger::Single, Trigger::Double, Trigger::Hold];

        // B1 is the pad's own key: its stored label and action are not what it
        // does, so name it as the inspector does.
        let (label, summary, key_icon, ha_status) =
            if index == octopad_core::config::RESERVED_BUTTON {
                (
                    "Pad control".to_string(),
                    "Layer and host".to_string(),
                    Some(AssetIcon::Layers),
                    None,
                )
            } else {
                let first = button.first_action();
                let icon = first
                    .as_ref()
                    .filter(|a| !a.is_none())
                    .map(|a| crate::kinds::kind_icon(&a.kind));
                (
                    button.label.clone(),
                    action_summary(&first.unwrap_or_else(Action::none)),
                    icon,
                    self.ha_status(&button),
                )
            };
        let tip = match &ha_status {
            Some((status, _)) => format!("{label}\n{summary}\n{status}"),
            None => format!("{label}\n{summary}"),
        };
        let movable = index != octopad_core::config::RESERVED_BUTTON;
        let dragged = DraggedKey {
            index: index as u8,
            label: label.clone().into(),
        };
        let entity = cx.entity();
        let edge = |lift: f32| BoxShadow {
            color: rgb(0x8c8c99).into(),
            offset: point(px(0.), px(lift)),
            blur_radius: px(0.),
            spread_radius: px(0.),
            inset: false,
        };
        let mut resting = vec![
            edge(5.),
            BoxShadow {
                color: hsla(0., 0., 0., 0.55),
                offset: point(px(0.), px(10.)),
                blur_radius: px(14.),
                spread_radius: px(0.),
                inset: false,
            },
        ];
        if selected {
            let accent: Hsla = p.accent().into();
            resting.push(BoxShadow {
                color: accent,
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(3.),
                inset: false,
            });
            resting.push(BoxShadow {
                color: Hsla { a: 0.5, ..accent },
                offset: point(px(0.), px(0.)),
                blur_radius: px(26.),
                spread_radius: px(2.),
                inset: false,
            });
        }

        let has_ha_status = ha_status.is_some();
        let status_row = ha_status.map(|(status, tone)| {
            let dot_color = if !self.snapshot.ha.connected {
                rgb(0x9a9ba6)
            } else {
                match tone {
                    octopad_core::ha::entities::HaTone::Active => p.color(p.ok),
                    octopad_core::ha::entities::HaTone::Inactive => rgb(0x9a9ba6),
                    octopad_core::ha::entities::HaTone::Unavailable => p.color(p.err),
                }
            };
            h_flex()
                .mt_auto()
                .gap_1p5()
                .items_center()
                .child(
                    div()
                        .size(px(8.))
                        .rounded_full()
                        .bg(dot_color)
                        .flex_shrink_0(),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(0x555a68))
                        .line_clamp(1)
                        .child(status),
                )
        });

        let mut card = v_flex()
            .id(("key", index))
            .relative()
            .flex_1()
            .min_w(px(84.))
            .h(px(118.))
            .overflow_hidden()
            .p_2p5()
            .gap_1()
            .rounded_xl()
            .bg(linear_gradient(
                180.,
                linear_color_stop(rgb(0xfbfbfd), 0.),
                linear_color_stop(rgb(0xd9d9e1), 1.),
            ))
            .border_1()
            .border_color(rgb(0xffffff))
            .shadow(resting)
            // The pad's own key went down: the cap sinks and glows briefly.
            .when(lit, |this| {
                let glow: Hsla = rgb(p.ok).into();
                this.top(px(4.)).shadow(vec![
                    edge(1.),
                    BoxShadow {
                        color: Hsla { a: 0.7, ..glow },
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(22.),
                        spread_radius: px(3.),
                        inset: false,
                    },
                ])
            })
            .cursor_pointer()
            // The tooltip would cover the menu that a right click opens.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|app, _, _, cx| {
                    app.key_menu_open = true;
                    cx.notify();
                }),
            )
            .on_hover(cx.listener(|app, hovered: &bool, _, cx| {
                if *hovered && app.key_menu_open {
                    app.key_menu_open = false;
                    cx.notify();
                }
            }))
            .when(!self.key_menu_open, |this| {
                this.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            })
            // The cap travels down when pressed.
            .active(|style| style.top(px(4.)).shadow(vec![edge(1.)]))
            .on_click(cx.listener(move |app, _, _, cx| {
                app.wanted = None;
                app.send(Command::SelectButton { index: index as u8 });
                cx.notify();
            }))
            .when(movable, |this| {
                let accent: Hsla = p.accent().into();
                this.on_drag(dragged, |key, _, _, cx| cx.new(|_| key.clone()))
                    .drag_over::<DraggedKey>(move |style, _, _, _| style.border_color(accent))
                    .on_drop(cx.listener(move |app, key: &DraggedKey, _, cx| {
                        if key.index != index as u8 {
                            app.send(Command::SwapButtons {
                                a: key.index,
                                b: index as u8,
                            });
                            cx.notify();
                        }
                    }))
            })
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .w(px(24.))
                                    .h(px(24.))
                                    .rounded_full()
                                    .bg(rgb(0x2a2b33))
                                    .text_color(rgb(0xffffff))
                                    .text_xs()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(format!("B{}", index + 1)),
                            )
                            .children(key_icon.map(|icon| {
                                Icon::new(icon)
                                    .size(px(13.))
                                    .text_color(rgb(0x4a4f5e))
                                    .flex_shrink_0()
                            })),
                    )
                    .child(h_flex().children(triggers.iter().map(|trigger| {
                        let bound = button
                            .actions(*trigger)
                            .iter()
                            .any(|action| !action.is_none());
                        let trigger = *trigger;
                        let dot = div().size(px(8.)).rounded_full().bg(p.color(if bound {
                            action_colour(&p, trigger)
                        } else {
                            0xbcbdc7
                        }));
                        let tip = format!(
                            "{}: {}",
                            trigger.label(),
                            if bound { "open" } else { "nothing yet" }
                        );
                        // The dot is small; what takes the click is not.
                        div()
                            .id(("dot", index * 3 + trigger.index()))
                            .p(px(4.))
                            .rounded_full()
                            .when(movable, |this| {
                                this.hover(|style| style.bg(rgb(0xc9c9d4)))
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(tip.clone()).build(window, cx)
                                    })
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        cx.stop_propagation();
                                        app.wanted = Some((index as u8, trigger));
                                        app.send(Command::SelectButton { index: index as u8 });
                                        cx.notify();
                                    }))
                            })
                            .child(dot)
                    }))),
            )
            .child(
                div()
                    .w_full()
                    .truncate()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(0x1f2027))
                    .child(label),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(0x555a68))
                    .line_clamp(if has_ha_status { 1 } else { 2 })
                    .child(summary.clone()),
            )
            .context_menu(move |menu, _, cx| {
                if !movable {
                    return menu.label("B1 belongs to the pad");
                }
                Self::key_menu(menu, &entity, index as u8, cx)
            });
        if let Some(row) = status_row {
            card = card.child(row);
        }
        card
    }

    /// Right click on a key: copy it, paste over it, empty it.
    fn key_menu(menu: PopupMenu, entity: &Entity<Self>, index: u8, cx: &App) -> PopupMenu {
        let copied = entity.read(cx).copied.clone();
        let menu = menu.item(Self::menu_item(entity, "Copy key", move |app, _| {
            let mode = app.snapshot.mode_index as usize;
            app.copied = app.snapshot.config.button(mode, index as usize).cloned();
        }));
        let paste = match &copied {
            Some(button) => format!("Paste \"{}\" here", button.label),
            None => "Paste".to_string(),
        };
        let empty = copied.is_none();
        menu.item(
            Self::menu_item(entity, paste, move |app, _| {
                if let Some(button) = copied.clone() {
                    app.send(Command::PasteButton {
                        index,
                        button: Box::new(button),
                    });
                }
            })
            .disabled(empty),
        )
        .separator()
        .item(Self::menu_item(entity, "Clear key", move |app, _| {
            app.send(Command::ClearButton { index });
        }))
    }

    /// Compact trigger-dot legend and gesture tips directly beneath the pad.
    fn trigger_legend_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let legend_dot = |colour: u32, text: &'static str| {
            h_flex()
                .gap_1()
                .items_center()
                .child(div().size(px(7.)).rounded_full().bg(p.color(colour)))
                .child(div().text_xs().text_color(p.muted()).child(text))
        };
        h_flex()
            .w_full()
            .max_w(px(820.))
            .gap_3()
            .items_center()
            .px_1()
            .child(legend_dot(p.trigger_single, "Single"))
            .child(legend_dot(p.trigger_double, "Double"))
            .child(legend_dot(p.trigger_hold, "Hold"))
            .child(div().flex_1())
            .child(muted_text(
                &p,
                "Drag to swap · Right-click menu · Ctrl+/ Cheat Sheet",
            ))
    }

    /// Dismissible first-run onboarding card shown until the user closes it.
    fn welcome_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let step = |num: &'static str, title: &'static str, body: &'static str| {
            v_flex()
                .flex_1()
                .min_w(px(160.))
                .gap_1()
                .child(
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .child(
                            div()
                                .size(px(18.))
                                .rounded_full()
                                .bg(p.accent())
                                .text_color(rgb(0xffffff))
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(num),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text())
                                .child(title),
                        ),
                )
                .child(muted_text(&p, body))
        };
        card(&p)
            .w_full()
            .max_w(px(820.))
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(Icon::new(AssetIcon::Sparkles).text_color(p.accent()))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text())
                            .child("Get started in 30 seconds"),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("welcome-dismiss")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Close)
                            .tooltip("Dismiss guide (bring it back in Settings > General)")
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.send(Command::SetWelcomeDismissed { dismissed: true });
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .gap_3()
                    .flex_wrap()
                    .items_start()
                    .child(step(
                        "1",
                        "Connect or edit offline",
                        "Plug in USB, pair Bluetooth, or set up buttons now.",
                    ))
                    .child(step(
                        "2",
                        "Pick a recipe or edit B2–B8",
                        "Each key holds Single, Double, and Hold actions across 2 layers.",
                    ))
                    .child(step(
                        "3",
                        "Press Ctrl+/ anytime",
                        "Pop up a floating 2×4 Cheat Sheet whenever you forget a key.",
                    )),
            )
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        Button::new("welcome-recipes")
                            .small()
                            .primary()
                            .label("Browse Presets & Ideas")
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.go(Page::Profiles, cx);
                            })),
                    )
                    .child(
                        Button::new("welcome-sheet")
                            .small()
                            .outline()
                            .label("Preview Cheat Sheet")
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.toggle_cheat_sheet(cx);
                                cx.notify();
                            })),
                    ),
            )
    }

    /// 4-card feature discovery strip so new users never miss key capabilities.
    fn feature_discovery_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let open = self.show_features;
        let ha_summary = if self.snapshot.ha.connected {
            format!("Connected · {} entities", self.snapshot.ha.entity_count)
        } else if self.snapshot.ha.configured {
            "Configured · check status".to_string()
        } else {
            "Lights, switches, webhooks & APIs".to_string()
        };
        let mon_summary = if !self.snapshot.monitors.is_empty() {
            format!(
                "{} monitor(s) · brightness & auto-switch",
                self.snapshot.monitors.len()
            )
        } else {
            "Brightness, contrast & USB switcher".to_string()
        };

        type TileClick = Box<dyn Fn(&mut OctoPadApp, &mut Context<OctoPadApp>)>;
        let tile = |id: &'static str,
                    icon: AssetIcon,
                    title: &'static str,
                    desc: String,
                    on_click: TileClick| {
            v_flex()
                .id(id)
                .flex_1()
                .min_w(px(210.))
                .p_3()
                .gap_1()
                .rounded_xl()
                .bg(p.card())
                .border_1()
                .border_color(p.border())
                .cursor_pointer()
                .hover(|s| s.border_color(p.accent()))
                .on_click(cx.listener(move |app, _, _, cx| {
                    on_click(app, cx);
                }))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(Icon::new(icon).size(px(15.)).text_color(p.accent()))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text())
                                .child(title),
                        ),
                )
                .child(muted_text(&p, desc))
        };

        v_flex()
            .w_full()
            .max_w(px(820.))
            .gap_2()
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.muted())
                            .child("DISCOVER FEATURES"),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("toggle-features")
                            .ghost()
                            .xsmall()
                            .label(if open { "Hide" } else { "Explore features" })
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.show_features = !app.show_features;
                                cx.notify();
                            })),
                    ),
            )
            .when(open, |this| {
                this.child(
                    h_flex()
                        .gap_2()
                        .child(tile(
                            "feat-hud",
                            AssetIcon::BookOpen,
                            "On-Screen HUD & Cheat Sheet",
                            "Floating OSD pill & 2×4 overlay (Ctrl+/)".into(),
                            Box::new(|app, cx| {
                                app.settings_tab = SettingsTab::General;
                                app.go(Page::Settings, cx);
                            }),
                        ))
                        .child(tile(
                            "feat-monitor",
                            AssetIcon::SunMedium,
                            "Monitor DDC/CI & Auto-Switch",
                            mon_summary,
                            Box::new(|app, cx| {
                                app.integrations_tab = IntegrationsTab::Monitor;
                                app.go(Page::Integrations, cx);
                            }),
                        )),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(tile(
                            "feat-ha",
                            AssetIcon::House,
                            "Home Assistant & Webhooks",
                            ha_summary,
                            Box::new(|app, cx| {
                                app.integrations_tab = IntegrationsTab::HomeAssistant;
                                app.go(Page::Integrations, cx);
                            }),
                        ))
                        .child(tile(
                            "feat-recipes",
                            AssetIcon::Lightbulb,
                            "1-Click Action Recipes",
                            "18 action kinds ready to drop onto any key".into(),
                            Box::new(|app, cx| {
                                app.go(Page::Profiles, cx);
                            }),
                        )),
                )
            })
    }

    fn inspector(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette(cx);
        let radii = window_corner_radii(window, cx);
        if self.snapshot.selected_button as usize == octopad_core::config::RESERVED_BUTTON {
            return self
                .reserved_inspector(&p, radii.bottom_right)
                .into_any_element();
        }
        // The header stays; the trigger tabs and the action rows scroll, so a
        // button with many actions is still reachable.
        v_flex()
            .w(px(380.))
            .flex_none()
            .h_full()
            .bg(p.panel())
            .rounded_br(radii.bottom_right)
            .border_l_1()
            .border_color(p.border())
            .child(
                v_flex()
                    .gap_1()
                    .p_4()
                    .pb_2()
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
                            .child(
                                div().text_xs().text_color(p.muted()).child(
                                    self.snapshot
                                        .config
                                        .mode(self.snapshot.mode_index as usize)
                                        .map(|mode| mode.name.as_str())
                                        .unwrap_or("")
                                        .to_string(),
                                ),
                            ),
                    )
                    .child(Input::new(&self.label_input)),
            )
            .child(div().px_4().pb_2().child(self.trigger_tabs(cx)))
            .child(
                div().flex_1().min_h_0().child(
                    v_flex()
                        .id("inspector-actions")
                        .size_full()
                        .px_4()
                        .pb_4()
                        .overflow_y_scrollbar()
                        .child(self.trigger_section(self.trigger_tab, window, cx)),
                ),
            )
            .into_any_element()
    }

    /// B1 controls the pad itself: show what each trigger does, nothing to edit.
    fn reserved_inspector(&self, p: &Palette, bottom_right: Pixels) -> impl IntoElement {
        let rows = octopad_core::config::RESERVED_BUTTON_ACTIONS
            .iter()
            .map(|(trigger, what)| {
                v_flex()
                    .gap_1()
                    .p_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(p.border())
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted())
                            .child(trigger.to_uppercase()),
                    )
                    .child(div().text_sm().text_color(p.text()).child(*what))
            });
        v_flex()
            .w(px(380.))
            .flex_none()
            .h_full()
            .bg(p.panel())
            .rounded_br(bottom_right)
            .border_l_1()
            .border_color(p.border())
            .gap_3()
            .p_4()
            .child(div().text_xs().text_color(p.muted()).child("BUTTON B1"))
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text())
                    .child("Pad control"),
            )
            .child(div().text_sm().text_color(p.muted()).child(
                "B1 runs on the pad itself, so it works with no app and cannot be \
                 reassigned. Its actions are fixed:",
            ))
            .children(rows)
    }

    fn trigger_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let labels = Trigger::ALL.iter().map(|trigger| {
            let count = self
                .snapshot
                .active_button
                .actions(*trigger)
                .iter()
                .filter(|action| !action.is_none())
                .count();
            format!("{} · {count}", trigger.label())
        });
        TabBar::new("triggers")
            .segmented()
            .selected_index(
                Trigger::ALL
                    .iter()
                    .position(|trigger| *trigger == self.trigger_tab)
                    .unwrap_or(0),
            )
            .on_click(cx.listener(|app, index: &usize, _, cx| {
                app.trigger_tab = Trigger::ALL[*index];
                cx.notify();
            }))
            .children(labels)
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
                        actions.iter().filter(|action| !action.is_none()).count()
                    )))
                    .child(div().flex_1())
                    .child(
                        Button::new(format!("add-{}", trigger.as_str()))
                            .ghost()
                            .small()
                            .icon(IconName::Plus)
                            .tooltip("Add an action")
                            .on_click(cx.listener(move |app, _, window, cx| {
                                // An empty row is already the place for one.
                                let actions = app.snapshot.active_button.actions(trigger);
                                let empty = actions.iter().position(Action::is_none);
                                if empty.is_none() {
                                    app.send(Command::AddAction {
                                        trigger,
                                        action: None,
                                    });
                                }
                                let row = empty.unwrap_or(actions.len());
                                app.pick_kind(trigger, row, window, cx);
                            })),
                    ),
            )
            .children(octopad_core::firmware::needs_app(&actions).map(|why| {
                h_flex().gap_2().items_center().child(
                    div()
                        .id("needs-app-tip")
                        .tooltip(move |window, cx| {
                            Tooltip::new(format!("{why}: keep OctoPad running.")).build(window, cx)
                        })
                        .child(pill(&p, p.warn, "App required")),
                )
            }))
            .children(actions.iter().enumerate().map(|(index, action)| {
                self.action_row(trigger, index, action, actions.len(), window, cx)
                    .into_any_element()
            }))
            .when(actions.iter().any(|a| !a.is_none()), |this| {
                this.child(
                    Button::new(format!("add-macro-{}", trigger.as_str()))
                        .outline()
                        .small()
                        .w_full()
                        .icon(IconName::Plus)
                        .label("Add another action (macro)")
                        .on_click(cx.listener(move |app, _, window, cx| {
                            let actions = app.snapshot.active_button.actions(trigger);
                            let empty = actions.iter().position(Action::is_none);
                            if empty.is_none() {
                                app.send(Command::AddAction {
                                    trigger,
                                    action: None,
                                });
                            }
                            let row = empty.unwrap_or(actions.len());
                            app.pick_kind(trigger, row, window, cx);
                        })),
                )
            })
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
        let at = (trigger, index);
        let picking = self.picker_row(trigger) == Some(index);
        let open = !picking && self.open_row == Some(at);
        let id = |part: &str| format!("{part}-{}-{index}", trigger.as_str());

        let header = h_flex()
            .items_center()
            .gap_1()
            .child(self.row_title(at, action, picking, open, cx))
            .when(count > 1, |row| {
                row.child(self.move_button(id("up"), at, -1, index > 0, cx))
                    .child(self.move_button(id("down"), at, 1, index + 1 < count, cx))
            })
            .when(picking && !action.is_none(), |row| {
                row.child(self.small_button(id("keep"), "Cancel", cx, |app, cx| {
                    app.picking = None;
                    cx.notify();
                }))
            })
            // The only row, still empty: there is nothing to remove.
            .when(count > 1 || !action.is_none(), |row| {
                row.child(
                    Button::new(id("del"))
                        .ghost()
                        .small()
                        .icon(IconName::Close)
                        .tooltip("Remove this action")
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.send(Command::RemoveAction { trigger, index });
                            app.picking = None;
                            app.open_row = None;
                            cx.notify();
                        })),
                )
            });

        h_flex()
            .gap_2()
            .p_2()
            .rounded_md()
            .bg(p.card())
            .border_1()
            .border_color(p.border())
            .child(
                div()
                    .w(px(3.))
                    .flex_none()
                    .h_full()
                    .rounded_full()
                    .bg(p.color(colour)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .child(header)
                    .when(picking, |row| {
                        row.child(self.kind_picker(trigger, index, action, cx))
                    })
                    .when(open, |row| {
                        row.child(self.action_form(trigger, index, action, window, cx))
                            .child(
                                h_flex()
                                    .gap_3()
                                    // The pad and the order of a list are not
                                    // something to try from here.
                                    .when(
                                        !matches!(action.kind.as_str(), "delay" | "mode_toggle"),
                                        |row| {
                                            row.child(
                                                Button::new(id("try"))
                                                    .outline()
                                                    .xsmall()
                                                    .label("Try it")
                                                    .tooltip("Run this action now, without the pad")
                                                    .disabled(!action.is_ready())
                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                        app.send(Command::TestAction {
                                                            trigger,
                                                            index,
                                                        });
                                                        cx.notify();
                                                    })),
                                            )
                                        },
                                    )
                                    .child(
                                        Button::new(id("kind"))
                                            .link()
                                            .xsmall()
                                            .label("Change to another action…")
                                            .on_click(cx.listener(move |app, _, window, cx| {
                                                app.pick_kind(trigger, index, window, cx);
                                            })),
                                    ),
                            )
                    }),
            )
    }

    /// What an action does, in one line. Clicking it opens or closes its form.
    fn row_title(
        &self,
        at: (Trigger, usize),
        action: &Action,
        picking: bool,
        open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette(cx);
        let (trigger, index) = at;
        if picking {
            return div()
                .flex_1()
                .text_sm()
                .text_color(p.text())
                .child("Choose an action")
                .into_any_element();
        }
        let empty = action.is_none();
        let (title, kind) = if empty {
            ("Choose an action".to_string(), None)
        } else {
            let label = Action::label_for_kind(&action.kind);
            (action_summary(action), Some(label))
        };
        let missing = !action.is_ready();
        Button::new(format!("row-{}-{index}", trigger.as_str()))
            .ghost()
            .flex_1()
            .min_w_0()
            .h(px(40.))
            .px_1()
            .justify_start()
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .child(Icon::new(crate::kinds::kind_icon(&action.kind)).text_color(p.muted()))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .items_start()
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_sm()
                                    .text_color(if missing { p.color(p.warn) } else { p.text() })
                                    .child(title),
                            )
                            .children(kind.map(|kind| muted_text(&p, kind))),
                    )
                    .child(
                        Icon::new(if open {
                            IconName::ChevronUp
                        } else {
                            IconName::ChevronDown
                        })
                        .text_color(p.muted()),
                    ),
            )
            .on_click(cx.listener(move |app, _, window, cx| {
                if empty {
                    app.pick_kind(trigger, index, window, cx);
                    return;
                }
                app.open_row = (!open).then_some(at);
                app.picking = None;
                app.advanced = false;
                app.recording = None;
                cx.notify();
            }))
            .into_any_element()
    }

    fn move_button(
        &self,
        id: String,
        at: (Trigger, usize),
        delta: i32,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (trigger, index) = at;
        Button::new(id)
            .ghost()
            .small()
            .icon(if delta < 0 {
                IconName::ArrowUp
            } else {
                IconName::ArrowDown
            })
            .tooltip(if delta < 0 {
                "Run earlier"
            } else {
                "Run later"
            })
            .disabled(!enabled)
            .on_click(cx.listener(move |app, _, _, cx| {
                app.send(Command::MoveAction {
                    trigger,
                    index,
                    delta,
                });
                // The open form goes along with its action.
                let other = index.saturating_add_signed(delta as isize);
                app.open_row = app.open_row.map(|(on, row)| match row {
                    row if on != trigger => (on, row),
                    row if row == index => (on, other),
                    row if row == other => (on, index),
                    row => (on, row),
                });
                app.picking = None;
                cx.notify();
            }))
    }
    // ---------------------------------------------------------------- console
    fn page_console(&self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        Button::new(id)
            .small()
            .outline()
            .label(label)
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
        let chip =
            Button::new(id)
                .small()
                .label(label)
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.send(Command::SelectUsbPort { name: port.clone() });
                    cx.notify();
                }));
        if active {
            chip.primary()
        } else {
            chip.outline()
        }
    }
    // --------------------------------------------------------- presets & ideas
    fn recipe_target(&self) -> u8 {
        if self.snapshot.selected_button as usize == octopad_core::config::RESERVED_BUTTON {
            1
        } else {
            self.snapshot.selected_button
        }
    }

    fn apply_recipe(&mut self, label: &str, actions: Vec<Action>, cx: &mut Context<Self>) {
        let target = self.recipe_target();
        let trigger = Trigger::Single;
        if self.snapshot.selected_button != target {
            self.send(Command::SelectButton { index: target });
        }
        // Build a complete Button copy with the recipe actions so multi-action
        // macros replace cleanly in a single undoable command.
        let mut button = self
            .snapshot
            .config
            .button(self.snapshot.mode_index as usize, target as usize)
            .cloned()
            .unwrap_or_default();
        button.label = label.to_string();
        *button.slot_mut(trigger) = octopad_core::config::TriggerSlot::from_actions(actions);
        self.wanted = Some((target, trigger));
        self.send(Command::PasteButton {
            index: target,
            button: Box::new(button),
        });
        self.message = Some((
            Level::Success,
            format!("Applied \"{label}\" to B{} (Single).", target + 1),
        ));
        self.go(Page::Buttons, cx);
    }

    fn recipe_cards(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let target = self.recipe_target();
        let recipes: Vec<(&str, AssetIcon, &str, &str, Vec<Action>)> = vec![
            (
                "r-day-night",
                AssetIcon::SunMedium,
                "Day / Night Brightness",
                "Toggle all monitors between 20% and 80% brightness.",
                vec![
                    Action::new("monitor_brightness")
                        .with("monitor", serde_json::json!("all"))
                        .with("feature", serde_json::json!("brightness"))
                        .with("mode", serde_json::json!("cycle"))
                        .with("presets", serde_json::json!([20, 80])),
                ],
            ),
            (
                "r-bright-up",
                AssetIcon::Sun,
                "Brightness +10%",
                "Bump brightness up on every DDC/CI monitor.",
                vec![
                    Action::new("monitor_brightness")
                        .with("monitor", serde_json::json!("all"))
                        .with("feature", serde_json::json!("brightness"))
                        .with("mode", serde_json::json!("step"))
                        .with("delta", serde_json::json!(10)),
                ],
            ),
            (
                "r-open-link",
                AssetIcon::Globe,
                "Open Favorite Link",
                "Launch Obsidian, VS Code, Notion, or any website.",
                vec![Action::new("open_url").with("url", serde_json::json!("obsidian://open"))],
            ),
            (
                "r-paste-snippet",
                AssetIcon::ClipboardPaste,
                "Paste Snippet & Emoji",
                "Paste multiline text instantly while restoring your clipboard.",
                vec![
                    Action::new("clipboard_paste")
                        .with(
                            "text",
                            serde_json::json!("Thanks! On it now 🚀\nI'll follow up shortly."),
                        )
                        .with("restoreClipboard", serde_json::json!(true))
                        .with("pressEnter", serde_json::json!(false))
                        .with("pasteShortcut", serde_json::json!("ctrl_v")),
                ],
            ),
            (
                "r-http-webhook",
                AssetIcon::Send,
                "Discord / n8n Webhook",
                "Send a custom POST JSON request to automations or WLED.",
                vec![
                    Action::new("http_request")
                        .with("method", serde_json::json!("POST"))
                        .with("url", serde_json::json!(""))
                        .with("bodyFormat", serde_json::json!("json"))
                        .with(
                            "body",
                            serde_json::json!("{\"content\": \"Hello from OctoPad!\"}"),
                        )
                        .with("headers", serde_json::json!([]))
                        .with("timeoutSecs", serde_json::json!(10)),
                ],
            ),
            (
                "r-focus-app",
                AssetIcon::AppWindow,
                "Focus or Launch App",
                "Jump to an open window on your cursor's monitor, or open it.",
                vec![
                    Action::new("launch_app")
                        .with("desktopId", serde_json::json!(""))
                        .with("appName", serde_json::json!(""))
                        .with("focusIfRunning", serde_json::json!(true)),
                ],
            ),
            (
                "r-work-macro",
                AssetIcon::Sparkles,
                "Work Mode (Macro)",
                "Multi-step: set monitors to 80% then open your favorite link.",
                vec![
                    Action::new("monitor_brightness")
                        .with("monitor", serde_json::json!("all"))
                        .with("feature", serde_json::json!("brightness"))
                        .with("mode", serde_json::json!("set"))
                        .with("value", serde_json::json!(80)),
                    Action::new("open_url").with("url", serde_json::json!("github.com")),
                ],
            ),
            (
                "r-audio-switch",
                AssetIcon::Volume2,
                "Switch Audio Output",
                "Cycle between headphones and speakers in one press.",
                vec![Action::new("audio_output").with("sinks", serde_json::json!([]))],
            ),
        ];

        let mut grid = v_flex().gap_2();
        for pair in recipes.chunks(2) {
            let mut row = h_flex().gap_2().items_stretch();
            for (id, icon, title, desc, actions) in pair {
                let id = *id;
                let title_str = (*title).to_string();
                let desc_str = (*desc).to_string();
                let acts = actions.clone();
                row = row.child(
                    h_flex()
                        .flex_1()
                        .min_w(px(260.))
                        .p_3()
                        .gap_3()
                        .items_center()
                        .rounded_xl()
                        .bg(p.card())
                        .border_1()
                        .border_color(p.border())
                        .child(
                            div()
                                .size(px(34.))
                                .flex_none()
                                .rounded_lg()
                                .bg(Hsla {
                                    a: 0.14,
                                    ..p.accent().into()
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(Icon::new(*icon).size(px(16.)).text_color(p.accent())),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.text())
                                        .child(title_str.clone()),
                                )
                                .child(muted_text(&p, desc_str)),
                        )
                        .child(
                            Button::new(id)
                                .small()
                                .outline()
                                .label(format!("Use on B{}", target + 1))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.apply_recipe(&title_str, acts.clone(), cx);
                                })),
                        ),
                );
            }
            grid = grid.child(row);
        }
        grid
    }

    pub(crate) fn page_profiles(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.palette(cx);
        let snapshot = self.snapshot.clone();
        let target = self.recipe_target();

        v_flex()
            .id("profiles-page")
            .flex_1()
            .min_h_0()
            .p_4()
            .gap_4()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text())
                            .child("Presets & Ideas"),
                    )
                    .child(muted_text(
                        &p,
                        format!(
                            "Drop a 1-click recipe onto B{}, or apply a full 8-key preset.",
                            target + 1
                        ),
                    )),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.muted())
                            .child("1-CLICK ACTION RECIPES"),
                    )
                    .child(self.recipe_cards(cx)),
            )
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.muted())
                    .child("FULL KEYMAP PRESETS"),
            )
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
                            .child(self.small_button("reset", "Reset to default", cx, |app, cx| {
                                app.request(crate::app::Pending::Reset, cx);
                            }))
                            .child(self.small_button("import", "Import…", cx, |app, cx| {
                                app.request(crate::app::Pending::Import, cx);
                            }))
                            .child(self.small_button("export", "Export…", cx, |app, cx| {
                                app.pick_profile_to_export(cx);
                            }))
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
        let button =
            Button::new(id)
                .small()
                .label(label)
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.send(command.clone());
                    cx.notify();
                }));
        if primary {
            button.primary()
        } else {
            button.outline()
        }
    }
    // ----------------------------------------------------------- integrations
    pub(crate) fn page_integrations(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.palette(cx);
        let tab = self.integrations_tab;
        v_flex()
            .flex_1()
            .min_h_0()
            .child(
                h_flex()
                    .p_4()
                    .pb_0()
                    .gap_3()
                    .items_center()
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text())
                                    .child("Integrations"),
                            )
                            .child(muted_text(
                                &p,
                                "Connect external displays and smart home services.",
                            )),
                    )
                    .child(div().flex_1())
                    .child(
                        TabBar::new("integrations-tabs")
                            .segmented()
                            .selected_index(
                                IntegrationsTab::ALL
                                    .iter()
                                    .position(|other| *other == tab)
                                    .unwrap_or(0),
                            )
                            .on_click(cx.listener(|app, index: &usize, _, cx| {
                                app.integrations_tab = IntegrationsTab::ALL[*index];
                                cx.notify();
                            }))
                            .children(IntegrationsTab::ALL.map(IntegrationsTab::label)),
                    ),
            )
            .child(match tab {
                IntegrationsTab::Monitor => self.settings_monitor(cx).into_any_element(),
                IntegrationsTab::HomeAssistant => self.settings_ha(cx).into_any_element(),
            })
    }

    // --------------------------------------------------------------- settings
    pub(crate) fn page_settings(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tab = self.settings_tab;
        let pending = self.snapshot.updates.pending_count();
        let labels = SettingsTab::ALL.map(|tab| {
            if tab == SettingsTab::Updates && pending > 0 {
                format!("{} · {pending}", tab.label())
            } else {
                tab.label().to_string()
            }
        });
        v_flex()
            .flex_1()
            .min_h_0()
            .child(
                h_flex().p_4().pb_0().child(
                    TabBar::new("settings-tabs")
                        .segmented()
                        .selected_index(
                            SettingsTab::ALL
                                .iter()
                                .position(|other| *other == tab)
                                .unwrap_or(0),
                        )
                        .on_click(cx.listener(|app, index: &usize, _, cx| {
                            app.settings_tab = SettingsTab::ALL[*index];
                            cx.notify();
                        }))
                        .children(labels),
                ),
            )
            .child(match tab {
                SettingsTab::General => self.settings_general(cx).into_any_element(),
                SettingsTab::Pad => self.settings_pad(cx).into_any_element(),
                SettingsTab::Updates => self.page_updates(window, cx).into_any_element(),
                SettingsTab::Console => self.page_console(window, cx).into_any_element(),
            })
    }

    /// How the window looks, on-screen HUD settings, and what this is.
    fn settings_general(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use octopad_core::HudPosition;

        let p = self.palette(cx);
        let hud = self.snapshot.hud.clone();
        let osd_on = hud.osd_enabled;
        let cheat_on = hud.cheat_sheet_on_layer_switch;
        let osd_ms = hud.osd_duration_ms;
        let cheat_ms = hud.cheat_sheet_duration_ms;

        let toggle_osd = {
            let mut next = hud.clone();
            next.osd_enabled = !osd_on;
            let btn = Button::new("hud-toggle-osd")
                .small()
                .label(if osd_on { "On" } else { "Off" })
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.send(Command::SetHudSettings {
                        settings: next.clone(),
                    });
                    cx.notify();
                }));
            if osd_on { btn.primary() } else { btn.outline() }
        };

        let toggle_cheat = {
            let mut next = hud.clone();
            next.cheat_sheet_on_layer_switch = !cheat_on;
            let btn = Button::new("hud-toggle-cheat")
                .small()
                .label(if cheat_on { "On" } else { "Off" })
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.send(Command::SetHudSettings {
                        settings: next.clone(),
                    });
                    cx.notify();
                }));
            if cheat_on {
                btn.primary()
            } else {
                btn.outline()
            }
        };

        let pos_chips = h_flex()
            .gap_1()
            .flex_wrap()
            .children(HudPosition::ALL.map(|pos| {
                let active = hud.position == pos;
                let mut next = hud.clone();
                next.position = pos;
                let chip = Button::new(format!("hud-pos-{}", pos.as_str()))
                    .xsmall()
                    .label(pos.label())
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.send(Command::SetHudSettings {
                            settings: next.clone(),
                        });
                        cx.notify();
                    }));
                if active {
                    chip.primary().into_any_element()
                } else {
                    chip.outline().into_any_element()
                }
            }));

        let duration_stepper =
            |id: &'static str,
             label: &'static str,
             value_ms: u32,
             step: i32,
             min_ms: u32,
             max_ms: u32,
             apply: fn(&mut octopad_core::HudSettings, u32)| {
                let mut dec_cfg = hud.clone();
                apply(
                    &mut dec_cfg,
                    (value_ms as i32 - step).clamp(min_ms as i32, max_ms as i32) as u32,
                );
                let mut inc_cfg = hud.clone();
                apply(
                    &mut inc_cfg,
                    (value_ms as i32 + step).clamp(min_ms as i32, max_ms as i32) as u32,
                );
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(muted_text(&p, label))
                    .child(div().flex_1())
                    .child(
                        Button::new(format!("{id}-dec"))
                            .xsmall()
                            .outline()
                            .label("−")
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.send(Command::SetHudSettings {
                                    settings: dec_cfg.clone(),
                                });
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .w(px(52.))
                            .text_xs()
                            .text_center()
                            .child(format!("{:.1} s", value_ms as f32 / 1000.0)),
                    )
                    .child(
                        Button::new(format!("{id}-inc"))
                            .xsmall()
                            .outline()
                            .label("+")
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.send(Command::SetHudSettings {
                                    settings: inc_cfg.clone(),
                                });
                                cx.notify();
                            })),
                    )
            };

        let mut hud_card = card(&p)
            .child(div().text_sm().child("On-screen HUD"))
            .child(muted_text(
                &p,
                "Show a compact floating pill when actions run and a 2x4 cheat sheet when switching layers, both at the chosen corner. Stored in ui.json on this machine.",
            ))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(muted_text(&p, "Action & status OSD"))
                    .child(div().flex_1())
                    .child(toggle_osd),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(muted_text(&p, "Cheat sheet on layer switch"))
                    .child(div().flex_1())
                    .child(toggle_cheat),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(muted_text(&p, "Position"))
                    .child(pos_chips),
            )
            .child(duration_stepper(
                "hud-osd-ms",
                "OSD duration",
                osd_ms,
                250,
                500,
                5000,
                |cfg, v| cfg.osd_duration_ms = v,
            ))
            .child(duration_stepper(
                "hud-cheat-ms",
                "Cheat-sheet duration",
                cheat_ms,
                500,
                1000,
                10_000,
                |cfg, v| cfg.cheat_sheet_duration_ms = v,
            ))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("hud-preview-osd")
                            .small()
                            .outline()
                            .label("Preview OSD")
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.preview_osd(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("hud-toggle-sheet-btn")
                            .small()
                            .outline()
                            .label("Show cheat sheet")
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.toggle_cheat_sheet(cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(muted_text(
                &p,
                "Press Ctrl+/ in the window, use the tray menu, or bind `octopad --cheat-sheet` as an OS global shortcut.",
            ));
        if self.hud.using_xwayland_popup() {
            hud_card = hud_card.child(muted_text(
                &p,
                "This Wayland session does not support layer-shell overlays; using XWayland popup windows at the chosen corner.",
            ));
        } else if self.hud.is_wayland_without_layer_shell() {
            hud_card = hud_card.child(muted_text(
                &p,
                "This Wayland session lacks both layer-shell and XWayland; background OSD pills use desktop notifications.",
            ));
        }

        settings_body("settings-general")
            .child(
                card(&p)
                    .child(div().text_sm().child("Appearance"))
                    .child(muted_text(
                        &p,
                        "System follows your OS light or dark mode automatically.",
                    ))
                    .child(self.theme_segment(cx)),
            )
            .child(hud_card)
            .child(
                card(&p)
                    .child(div().text_sm().child("About OctoPad"))
                    .child(muted_text(
                        &p,
                        &format!(
                            "OctoPad v{}. Native app for an 8-key macropad with Home Assistant and local actions. MIT License - SamVivan and the OctoPad contributors.",
                            self.snapshot.app_version
                        ),
                    ))
                    .when(self.snapshot.welcome_dismissed, |this| {
                        this.child(h_flex().child(
                            Button::new("show-welcome-again")
                                .small()
                                .outline()
                                .label("Show welcome guide again")
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.send(Command::SetWelcomeDismissed { dismissed: false });
                                    app.go(Page::Buttons, cx);
                                })),
                        ))
                    }),
            )
    }

    /// The pad: what it is, how it is connected and how it reads a press.
    fn settings_pad(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let config = &self.snapshot.config;
        settings_body("settings-pad")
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
                            .child(self.link_segment(cx)),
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
                    .child(div().text_sm().child("Host keymap"))
                    .child(muted_text(
                        &p,
                        "The pad keeps two keymaps, one per paired machine. Choose which one this machine owns.",
                    ))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(self.host_segment(cx)),
                    ),
            )
    }

    /// The Home Assistant server.
    fn settings_monitor(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use octopad_core::platform::monitor::{COMMON_INPUTS, standard_input_label};

        let p = self.palette(cx);
        let monitors = &self.snapshot.monitors;
        let loading = self.snapshot.monitors_loading;
        let auto = &self.snapshot.monitor_auto_switch;

        let refresh_btn = Button::new("monitor-refresh")
            .outline()
            .small()
            .disabled(loading)
            .label(if loading { "Scanning…" } else { "Refresh" })
            .on_click(cx.listener(|app, _, _, cx| {
                app.send(Command::RefreshMonitors);
                cx.notify();
            }));

        let mut monitors_card = card(&p).child(
            h_flex()
                .items_center()
                .gap_2()
                .child(div().text_sm().child("Monitors (DDC/CI)"))
                .child(div().flex_1())
                .child(refresh_btn),
        );

        if monitors.is_empty() && !loading {
            monitors_card = monitors_card.child(muted_text(
                &p,
                "No DDC/CI monitor detected yet. Enable DDC/CI in your monitor OSD. On Linux, install `ddcutil` and join the `i2c` group.",
            ));
        } else {
            for monitor in monitors {
                let current_label = monitor
                    .current_input
                    .map(|code| {
                        monitor
                            .inputs
                            .iter()
                            .find(|opt| opt.code == code)
                            .map(|opt| format!("{} (0x{code:02X})", opt.label))
                            .unwrap_or_else(|| {
                                format!("{} (0x{code:02X})", standard_input_label(code))
                            })
                    })
                    .unwrap_or_else(|| "Unknown".into());
                let input_buttons =
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .children(monitor.inputs.iter().map(|opt| {
                            let mon_id = monitor.id.clone();
                            let code = opt.code;
                            let label = opt.label.clone();
                            let is_current = monitor.current_input == Some(code);
                            let btn = Button::new(format!("mon-test-{}-{code:02x}", monitor.id))
                                .small()
                                .label(format!("Switch to {} (0x{code:02X})", opt.label))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.send(Command::TestMonitorInput {
                                        monitor_id: Some(mon_id.clone()),
                                        code,
                                        label: Some(label.clone()),
                                    });
                                    cx.notify();
                                }));
                            if is_current {
                                btn.primary()
                            } else {
                                btn.outline()
                            }
                        }));
                monitors_card = monitors_card.child(
                    v_flex()
                        .gap_2()
                        .p_3()
                        .rounded_lg()
                        .border_1()
                        .border_color(p.border())
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(div().text_sm().child(monitor.name.clone()))
                                .child(muted_text(&p, monitor.id.clone()))
                                .child(div().flex_1())
                                .child(pill(
                                    &p,
                                    if monitor.current_input.is_some() {
                                        p.ok
                                    } else {
                                        p.muted
                                    },
                                    &current_label,
                                )),
                        )
                        .when(!monitor.inputs.is_empty(), |this| this.child(input_buttons)),
                );
            }
        }

        let enabled_seg = TabBar::new("monitor-auto-enabled")
            .segmented()
            .small()
            .selected_index(usize::from(auto.enabled))
            .on_click(cx.listener(|app, index: &usize, _, cx| {
                let mut next = app.snapshot.monitor_auto_switch.clone();
                next.enabled = *index == 1;
                app.send(Command::SetMonitorAutoSwitch { config: next });
                cx.notify();
            }))
            .children(["Off", "On"]);

        let trigger_seg = TabBar::new("monitor-auto-trigger")
            .segmented()
            .small()
            .selected_index(match auto.trigger {
                MonitorAutoTrigger::OnUsbDisconnect => 0,
                MonitorAutoTrigger::OnUsbConnect => 1,
            })
            .on_click(cx.listener(|app, index: &usize, _, cx| {
                let mut next = app.snapshot.monitor_auto_switch.clone();
                next.trigger = if *index == 0 {
                    MonitorAutoTrigger::OnUsbDisconnect
                } else {
                    MonitorAutoTrigger::OnUsbConnect
                };
                app.send(Command::SetMonitorAutoSwitch { config: next });
                cx.notify();
            }))
            .children(["When USB disconnects", "When USB connects"]);

        let chosen_mon = auto.monitor_id.as_deref();
        let monitor_pick = h_flex()
            .gap_2()
            .flex_wrap()
            .child({
                let btn = Button::new("auto-mon-any")
                    .small()
                    .label("Auto (first)")
                    .on_click(cx.listener(|app, _, _, cx| {
                        let mut next = app.snapshot.monitor_auto_switch.clone();
                        next.monitor_id = None;
                        app.send(Command::SetMonitorAutoSwitch { config: next });
                        cx.notify();
                    }));
                if chosen_mon.is_none() {
                    btn.primary()
                } else {
                    btn.outline()
                }
            })
            .children(monitors.iter().map(|monitor| {
                let mon_id = monitor.id.clone();
                let selected = chosen_mon == Some(mon_id.as_str());
                let btn = Button::new(format!("auto-mon-{}", monitor.id))
                    .small()
                    .label(monitor.name.clone())
                    .on_click(cx.listener(move |app, _, _, cx| {
                        let mut next = app.snapshot.monitor_auto_switch.clone();
                        next.monitor_id = Some(mon_id.clone());
                        app.send(Command::SetMonitorAutoSwitch { config: next });
                        cx.notify();
                    }));
                if selected {
                    btn.primary()
                } else {
                    btn.outline()
                }
            }));

        let active_monitor = match chosen_mon {
            Some(id) => monitors.iter().find(|m| m.id == id),
            None => monitors.first(),
        };
        let target_options: Vec<(u8, String)> = active_monitor
            .filter(|m| !m.inputs.is_empty())
            .map(|m| m.inputs.iter().map(|i| (i.code, i.label.clone())).collect())
            .unwrap_or_else(|| {
                COMMON_INPUTS
                    .iter()
                    .map(|(code, label)| (*code, (*label).to_string()))
                    .collect()
            });
        let target_pick = h_flex()
            .gap_2()
            .flex_wrap()
            .children(target_options.into_iter().map(|(code, label)| {
                let selected = auto.target_input == Some(code);
                let btn = Button::new(format!("auto-in-{code:02x}"))
                    .small()
                    .label(format!("{label} (0x{code:02X})"))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        let mut next = app.snapshot.monitor_auto_switch.clone();
                        next.target_input = Some(code);
                        next.target_label = Some(label.clone());
                        app.send(Command::SetMonitorAutoSwitch { config: next });
                        cx.notify();
                    }));
                if selected {
                    btn.primary()
                } else {
                    btn.outline()
                }
            }));

        let auto_card = card(&p)
            .child(div().text_sm().child("Auto-switch with USB switcher"))
            .child(muted_text(
                &p,
                "When OctoPad is plugged into your USB switcher, this machine can switch the monitor automatically via DDC/CI whenever you toggle the switcher. Saved per machine in ui.json.",
            ))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(muted_text(&p, "Auto-switch"))
                    .child(div().flex_1())
                    .child(enabled_seg),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(muted_text(&p, "Trigger"))
                    .child(div().flex_1())
                    .child(trigger_seg),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(muted_text(&p, "Monitor"))
                    .child(monitor_pick),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(muted_text(&p, "Target input (the other computer's port)"))
                    .child(target_pick),
            )
            .child(muted_text(
                &p,
                "Safety: ignores firmware USB release, waits for a stable 3 s connection, applies a 3 s cooldown, and skips switching if the monitor is already on the target input.",
            ));

        settings_body("settings-monitor")
            .child(monitors_card)
            .child(auto_card)
    }

    fn settings_ha(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        settings_body("settings-ha").child(
            card(&p)
                .child(div().text_sm().child("Home Assistant"))
                .child(muted_text(
                    &p,
                    match self.snapshot.ha.token_storage.as_str() {
                        "keyring" => {
                            "The token is kept in the system keyring (Windows Credential Manager or Secret Service), not in any file."
                        }
                        "file" => {
                            "No system keyring was available, so the token is stored in plain text in ha_config.json."
                        }
                        _ => {
                            "The token goes to the system keyring when one is available, otherwise to ha_config.json."
                        }
                    },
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
                        .child(
                            self.small_button("ha-save", "Save and test", cx, |app, cx| {
                                let url = app.ha_url_input.read(cx).value().to_string();
                                let token = app.ha_token_input.read(cx).value().to_string();
                                app.send(Command::SetHaCredentials { url, token });
                                cx.notify();
                            }),
                        )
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

    fn theme_segment(&self, cx: &mut Context<Self>) -> impl IntoElement {
        const CHOICES: [ThemePref; 3] = [ThemePref::Dark, ThemePref::Light, ThemePref::System];
        TabBar::new("theme")
            .segmented()
            .small()
            .selected_index(
                CHOICES
                    .iter()
                    .position(|choice| *choice == self.snapshot.theme)
                    .unwrap_or(2),
            )
            .on_click(cx.listener(|app, index: &usize, _, cx| {
                let theme = CHOICES[*index];
                app.send(Command::SetTheme { theme });
                crate::theme::apply(theme, cx);
                cx.notify();
            }))
            .children(CHOICES.map(|choice| title_case(choice.as_str())))
    }

    fn link_segment(&self, cx: &mut Context<Self>) -> impl IntoElement {
        const POLICIES: [InputLinkPolicy; 3] = [
            InputLinkPolicy::Auto,
            InputLinkPolicy::Wired,
            InputLinkPolicy::Bluetooth,
        ];
        TabBar::new("input-link")
            .segmented()
            .small()
            .selected_index(
                POLICIES
                    .iter()
                    .position(|policy| *policy == self.snapshot.links.policy)
                    .unwrap_or(0),
            )
            .on_click(cx.listener(|app, index: &usize, _, cx| {
                app.send(Command::SetInputLink {
                    policy: POLICIES[*index],
                });
                cx.notify();
            }))
            .children(POLICIES.map(|policy| title_case(policy.as_str())))
    }
    fn host_segment(&self, cx: &mut Context<Self>) -> impl IntoElement {
        TabBar::new("host-slot")
            .segmented()
            .selected_index(self.snapshot.config.host_slot as usize)
            .on_click(cx.listener(|app, index: &usize, _, cx| {
                app.send(Command::SetHostSlot { slot: *index as u8 });
                cx.notify();
            }))
            .children(["Host 1", "Host 2"])
    }
    // ---------------------------------------------------------------- updates
    fn page_updates(&self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        // A pad that has not reported a version is not "up to date" — it is a
        // pad we have not heard from yet.
        let pad_firmware = match self.snapshot.device.firmware_version.clone() {
            Some(version) => version,
            None if self.snapshot.serial.connected || self.snapshot.ble.connected => {
                "not reported yet".to_string()
            }
            None => "connect the pad".to_string(),
        };
        let firmware_update = match &updates.firmware_version {
            Some(v) => format!("v{v} available"),
            None if self.snapshot.device.firmware_version.is_none() => {
                "connect the pad to check".to_string()
            }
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
            .child(
                card(&p)
                    .child(row("Application", format!("v{}", self.snapshot.app_version)))
                    .child(row("App update", offered(&updates.app_version)))
                    .child(row("Pad firmware", pad_firmware))
                    .child(row("Firmware update", firmware_update))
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
                        Button::new("release-notes")
                            .link()
                            .small()
                            .label("Release notes")
                            .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url)))
                    })),
            )
            .child(muted_text(
                &p,
                "Updates come from the signed release feed; a download is installed only when its size and checksum match.",
            ))
    }
}
