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
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, WindowExt as _, h_flex,
    v_flex, window_corner_radii,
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

/// Soft-tinted selectable chip: avoids solid neon-purple blobs while keeping
/// active selections unmistakably crisp in both light and dark modes.
pub(crate) fn soft_chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    full_flex: bool,
    p: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let accent_hsla: Hsla = p.accent().into();
    let (bg, border, text) = if active {
        (
            Hsla {
                a: if p.dark { 0.18 } else { 0.11 },
                ..accent_hsla
            },
            Hsla {
                a: if p.dark { 0.55 } else { 0.45 },
                ..accent_hsla
            },
            if p.dark { rgb(0xc4b8ff) } else { rgb(0x4f42d4) },
        )
    } else {
        (
            if p.dark {
                rgb(0x202532).into()
            } else {
                rgb(0xf6f8fc).into()
            },
            p.border().into(),
            p.text(),
        )
    };
    let hover_bg: Rgba = if p.dark { rgb(0x282f40) } else { rgb(0xebeff7) };
    div()
        .id(id)
        .cursor_pointer()
        .when(full_flex, |d| d.flex_1().min_w_0())
        .rounded_lg()
        .px_2p5()
        .py_1()
        .text_xs()
        .text_color(text)
        .when(active, |d| d.font_weight(FontWeight::MEDIUM))
        .bg(bg)
        .border_1()
        .border_color(border)
        .when(!active, |d| d.hover(move |s| s.bg(hover_bg)))
        .flex()
        .items_center()
        .justify_center()
        .on_click(on_click)
        .child(label.into())
        .into_any_element()
}

/// Neutral segmented tray for mutually exclusive options (macOS / Linear style).
pub(crate) fn segmented_control(
    id_prefix: String,
    options: Vec<(String, bool, Option<String>)>,
    full_width: bool,
    p: &Palette,
    on_pick: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let on_pick = std::rc::Rc::new(on_pick);
    let tray_bg = if p.dark { rgb(0x11141b) } else { rgb(0xe8ecf4) };
    let active_bg = if p.dark { rgb(0x2b3142) } else { rgb(0xffffff) };
    let text_col = p.text();
    let muted_col = p.muted();
    let mut tray = h_flex()
        .when(full_width, |d| d.w_full())
        .p(px(2.))
        .gap(px(2.))
        .rounded_lg()
        .bg(tray_bg)
        .border_1()
        .border_color(p.border());
    for (i, (label, active, tip)) in options.into_iter().enumerate() {
        let on_pick = on_pick.clone();
        let seg = div()
            .id(SharedString::from(format!("{id_prefix}-seg-{i}")))
            .cursor_pointer()
            .when(full_width, |d| d.flex_1().min_w_0())
            .rounded_md()
            .px_2p5()
            .py_1()
            .text_xs()
            .flex()
            .items_center()
            .justify_center()
            .when(active, |d| {
                d.bg(active_bg)
                    .text_color(text_col)
                    .font_weight(FontWeight::MEDIUM)
            })
            .when(!active, |d| {
                d.text_color(muted_col)
                    .hover(move |s| s.text_color(text_col))
            })
            .on_click(move |_, window, cx| on_pick(i, window, cx))
            .child(div().truncate().child(label));
        let seg = if let Some(tip) = tip {
            seg.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        } else {
            seg
        };
        tray = tray.child(seg);
    }
    tray.into_any_element()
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
                        .child(self.trigger_legend_bar(cx)),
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
            .bg(if p.dark { rgb(0x0c0e13) } else { rgb(0x14161d) })
            .border_2()
            .border_color(if p.dark { rgb(0x1e222d) } else { rgb(0x262a36) })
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
        let is_reserved = index == octopad_core::config::RESERVED_BUTTON;

        // B1 is the pad's own key: its stored label and action are not what it
        // does, so name it as the inspector does.
        let (label, summary, key_icon, cat_colour, is_empty, ha_status) = if is_reserved {
            (
                "Pad control".to_string(),
                "Layer and host".to_string(),
                Some(AssetIcon::Layers),
                crate::kinds::kind_colour("mode_toggle", p.dark),
                false,
                None,
            )
        } else {
            let first = button.first_action().filter(|a| !a.is_none());
            let icon = first.as_ref().map(|a| crate::kinds::kind_icon(&a.kind));
            let cat = first
                .as_ref()
                .map(|a| crate::kinds::kind_colour(&a.kind, p.dark))
                .unwrap_or_else(|| crate::kinds::kind_colour("none", p.dark));
            let empty = first.is_none();
            (
                button.label.clone(),
                action_summary(&first.unwrap_or_else(Action::none)),
                icon,
                cat,
                empty,
                self.ha_status(&button),
            )
        };
        let tip = match &ha_status {
            Some((status, _)) => format!("{label}\n{summary}\n{status}"),
            None => format!("{label}\n{summary}"),
        };
        let movable = !is_reserved;
        let dragged = DraggedKey {
            index: index as u8,
            label: label.clone().into(),
        };
        let entity = cx.entity();

        let (cap_top, cap_bot, cap_border, edge_col, label_col, badge_bg, badge_fg, badge_border) =
            if p.dark {
                if is_empty {
                    (
                        rgb(0x1a1e28),
                        rgb(0x151821),
                        rgb(0x262c3a),
                        rgb(0x0d0f14),
                        rgb(0x6e778a),
                        rgb(0x13161e),
                        rgb(0x6e778a),
                        rgb(0x262c3a),
                    )
                } else {
                    (
                        rgb(0x272c3a),
                        rgb(0x1c202b),
                        rgb(0x353c4f),
                        rgb(0x101219),
                        rgb(0xf0f2f7),
                        rgb(0x13161e),
                        rgb(0x94a3b8),
                        rgb(0x2b3142),
                    )
                }
            } else if is_empty {
                (
                    rgb(0xf0f2f7),
                    rgb(0xe1e5ee),
                    rgb(0xe3e7f0),
                    rgb(0xa3aab8),
                    rgb(0x7c8599),
                    rgb(0xe6eaf2),
                    rgb(0x7c8599),
                    rgb(0xd4dae6),
                )
            } else {
                (
                    rgb(0xffffff),
                    rgb(0xeceff5),
                    rgb(0xffffff),
                    rgb(0x9aa1b2),
                    rgb(0x161922),
                    rgb(0xe6eaf2),
                    rgb(0x4b5568),
                    rgb(0xd4dae6),
                )
            };
        let unbound_dot = if p.dark { 0x3a4152 } else { 0xc6cbd6 };
        let dot_hover = if p.dark { rgb(0x353c4f) } else { rgb(0xd8dde8) };
        let cat_hsla: Hsla = rgb(cat_colour).into();

        let edge = move |lift: f32| BoxShadow {
            color: edge_col.into(),
            offset: point(px(0.), px(lift)),
            blur_radius: px(0.),
            spread_radius: px(0.),
            inset: false,
        };
        let mut resting = vec![
            edge(5.),
            BoxShadow {
                color: hsla(0., 0., 0., 0.50),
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
                spread_radius: px(2.5),
                inset: false,
            });
            resting.push(BoxShadow {
                color: Hsla { a: 0.42, ..accent },
                offset: point(px(0.), px(0.)),
                blur_radius: px(22.),
                spread_radius: px(1.),
                inset: false,
            });
        }

        let ha_dot = ha_status.map(|(_, tone)| {
            if !self.snapshot.ha.connected {
                rgb(0x9a9ba6)
            } else {
                match tone {
                    octopad_core::ha::entities::HaTone::Active => p.color(p.ok),
                    octopad_core::ha::entities::HaTone::Inactive => rgb(0x9a9ba6),
                    octopad_core::ha::entities::HaTone::Unavailable => p.color(p.err),
                }
            }
        });

        let center_icon = if let Some(icon) = key_icon {
            div()
                .size(px(40.))
                .rounded_xl()
                .bg(Hsla {
                    a: if p.dark { 0.18 } else { 0.12 },
                    ..cat_hsla
                })
                .border_1()
                .border_color(Hsla {
                    a: if p.dark { 0.30 } else { 0.20 },
                    ..cat_hsla
                })
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(icon).size(px(21.)).text_color(rgb(cat_colour)))
        } else {
            div()
                .size(px(36.))
                .rounded_xl()
                .bg(if p.dark { rgb(0x202532) } else { rgb(0xe5e9f2) })
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new(AssetIcon::Plus)
                        .size(px(17.))
                        .text_color(if p.dark { rgb(0x5c6578) } else { rgb(0x8b95a8) }),
                )
        };

        v_flex()
            .id(("key", index))
            .relative()
            .flex_1()
            .min_w(px(84.))
            .h(px(124.))
            .overflow_hidden()
            .p_2p5()
            .gap_1()
            .rounded_xl()
            .bg(linear_gradient(
                180.,
                linear_color_stop(cap_top, 0.),
                linear_color_stop(cap_bot, 1.),
            ))
            .border_1()
            .border_color(cap_border)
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
                        div()
                            .h(px(22.))
                            .px_1p5()
                            .rounded_md()
                            .bg(badge_bg)
                            .border_1()
                            .border_color(badge_border)
                            .text_color(badge_fg)
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(format!("B{}", index + 1)),
                    )
                    .child(h_flex().children(triggers.iter().map(|trigger| {
                        let bound = button
                            .actions(*trigger)
                            .iter()
                            .any(|action| !action.is_none());
                        let trigger = *trigger;
                        let dot = div().size(px(7.)).rounded_full().bg(p.color(if bound {
                            action_colour(&p, trigger)
                        } else {
                            unbound_dot
                        }));
                        let tip = format!(
                            "{}: {}",
                            trigger.label(),
                            if bound { "open" } else { "nothing yet" }
                        );
                        // The dot is small; what takes the click is not.
                        div()
                            .id(("dot", index * 3 + trigger.index()))
                            .p(px(3.5))
                            .rounded_full()
                            .when(movable, |this| {
                                this.hover(move |style| style.bg(dot_hover))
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
                    .flex_1()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(center_icon),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_1()
                    .items_center()
                    .justify_center()
                    .children(
                        ha_dot.map(|col| div().size(px(7.)).rounded_full().bg(col).flex_shrink_0()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(label_col)
                            .text_center()
                            .child(label),
                    ),
            )
            .context_menu(move |menu, _, cx| {
                if !movable {
                    return menu.label("B1 belongs to the pad");
                }
                Self::key_menu(menu, &entity, index as u8, cx)
            })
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

    /// Quiet utility bar directly beneath the pad: trigger legend on the left,
    /// compact quick actions on the right.
    fn trigger_legend_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let legend_dot = |colour: u32, text: &'static str| {
            h_flex()
                .gap_1()
                .items_center()
                .child(div().size(px(7.)).rounded_full().bg(p.color(colour)))
                .child(div().text_xs().text_color(p.muted()).child(text))
        };
        let guide_btn = Button::new("bar-guide")
            .xsmall()
            .icon(AssetIcon::CircleQuestionMark)
            .label("Guide")
            .tooltip("Quick 30-second guide & tips")
            .on_click(cx.listener(|app, _, window, cx| {
                app.open_guide_dialog(window, cx);
            }));
        let guide_btn = if !self.snapshot.welcome_dismissed {
            guide_btn.outline()
        } else {
            guide_btn.ghost()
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
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(
                        Button::new("bar-recipes")
                            .ghost()
                            .xsmall()
                            .icon(AssetIcon::Sparkles)
                            .label("Recipes")
                            .tooltip("1-click recipes & full presets")
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.go(Page::Profiles, cx);
                            })),
                    )
                    .child(
                        Button::new("bar-cheat-sheet")
                            .ghost()
                            .xsmall()
                            .icon(AssetIcon::BookOpen)
                            .label("Cheat Sheet")
                            .tooltip("Toggle 2×4 Cheat Sheet overlay (Ctrl+/)")
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.toggle_cheat_sheet(cx);
                                cx.notify();
                            })),
                    )
                    .child(guide_btn),
            )
    }

    /// Lightweight modal holding the 3-step quick start guide and gesture tips.
    pub(crate) fn open_guide_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entity = cx.entity();
        window.open_dialog(cx, move |dialog, _, cx| {
            let p = crate::theme::palette(cx.theme());
            let badge_fg = cx.theme().primary_foreground;
            let step = |num: &'static str, title: &'static str, body: &'static str| {
                h_flex()
                    .gap_3()
                    .items_start()
                    .child(
                        div()
                            .size(px(22.))
                            .flex_none()
                            .rounded_full()
                            .bg(p.accent())
                            .text_color(badge_fg)
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(num),
                    )
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text())
                                    .child(title),
                            )
                            .child(muted_text(&p, body)),
                    )
            };
            dialog
                .title("Quick Start Guide")
                .w(px(460.))
                .child(
                    v_flex()
                        .gap_3()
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
                            "Press Ctrl+/ for Cheat Sheet",
                            "Pop up a floating 2×4 overlay anytime you forget a key.",
                        ))
                        .child(
                            div()
                                .mt_1()
                                .px_3()
                                .py_2()
                                .rounded_lg()
                                .bg(p.panel())
                                .border_1()
                                .border_color(p.border())
                                .child(muted_text(
                                    &p,
                                    "Drag to swap · Right-click menu · Click trigger dots to jump",
                                )),
                        ),
                )
                .footer(
                    h_flex()
                        .gap_2()
                        .justify_end()
                        .child(
                            Button::new("guide-recipes")
                                .outline()
                                .label("Browse Recipes")
                                .on_click({
                                    let entity = entity.clone();
                                    move |_, window, cx| {
                                        entity.update(cx, |app, cx| app.go(Page::Profiles, cx));
                                        window.close_dialog(cx);
                                    }
                                }),
                        )
                        .child(Button::new("guide-ok").primary().label("Got it").on_click({
                            let entity = entity.clone();
                            move |_, window, cx| {
                                entity.update(cx, |app, cx| {
                                    app.send(Command::SetWelcomeDismissed { dismissed: true });
                                    cx.notify();
                                });
                                window.close_dialog(cx);
                            }
                        })),
                )
        });
    }

    fn inspector(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette(cx);
        let radii = window_corner_radii(window, cx);
        if self.snapshot.selected_button as usize == octopad_core::config::RESERVED_BUTTON {
            return self
                .reserved_inspector(&p, radii.bottom_right)
                .into_any_element();
        }
        let needs_app = octopad_core::firmware::needs_app(
            &self.snapshot.active_button.actions(self.trigger_tab),
        );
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
                            .children(needs_app.map(|why| {
                                div()
                                    .id("needs-app-tip")
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(format!("{why}: keep OctoPad running."))
                                            .build(window, cx)
                                    })
                                    .child(pill(&p, p.warn, "App"))
                            }))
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
        let actions = self.snapshot.active_button.actions(trigger);

        v_flex()
            .gap_2()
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
        let at = (trigger, index);
        let picking = self.picker_row(trigger) == Some(index);
        let open = !picking && self.open_row == Some(at);
        let id = |part: &str| format!("{part}-{}-{index}", trigger.as_str());
        let footer_bg = if p.dark { rgb(0x161922) } else { rgb(0xf8f9fc) };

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

        v_flex()
            .w_full()
            .overflow_hidden()
            .rounded_xl()
            .bg(p.card())
            .border_1()
            .border_color(p.border())
            // Zone 1: Header
            .child(div().px_2p5().py_1p5().child(header))
            // Zone 2: Body
            .when(picking, |card| {
                card.child(
                    v_flex()
                        .border_t_1()
                        .border_color(p.border())
                        .p_3()
                        .gap_3()
                        .child(self.kind_picker(trigger, index, action, cx)),
                )
            })
            .when(open, |card| {
                card.child(
                    v_flex()
                        .border_t_1()
                        .border_color(p.border())
                        .p_3()
                        .gap_3()
                        .child(self.action_form(trigger, index, action, window, cx)),
                )
                // Zone 3: Footer bar
                .child(
                    h_flex()
                        .border_t_1()
                        .border_color(p.border())
                        .bg(footer_bg)
                        .px_3()
                        .py_2()
                        .items_center()
                        .gap_2()
                        .when(
                            !matches!(action.kind.as_str(), "delay" | "mode_toggle"),
                            |row| {
                                row.child(
                                    Button::new(id("try"))
                                        .outline()
                                        .xsmall()
                                        .icon(AssetIcon::Play)
                                        .label("Test")
                                        .tooltip("Run this action now, without the pad")
                                        .disabled(!action.is_ready())
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            app.send(Command::TestAction { trigger, index });
                                            cx.notify();
                                        })),
                                )
                            },
                        )
                        .child(div().flex_1())
                        .child(
                            Button::new(id("kind"))
                                .ghost()
                                .xsmall()
                                .icon(AssetIcon::ArrowLeftRight)
                                .label("Change")
                                .tooltip("Switch to another action type")
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    app.pick_kind(trigger, index, window, cx);
                                })),
                        ),
                )
            })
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
        let cat = crate::kinds::kind_colour(&action.kind, p.dark);
        let cat_hsla: Hsla = rgb(cat).into();
        Button::new(format!("row-{}-{index}", trigger.as_str()))
            .ghost()
            .flex_1()
            .min_w_0()
            .h(px(46.))
            .px_1()
            .justify_start()
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2p5()
                    .items_center()
                    .child(
                        div()
                            .size(px(34.))
                            .flex_none()
                            .rounded_lg()
                            .bg(Hsla {
                                a: if p.dark { 0.16 } else { 0.12 },
                                ..cat_hsla
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                Icon::new(crate::kinds::kind_icon(&action.kind))
                                    .size(px(17.))
                                    .text_color(rgb(cat)),
                            ),
                    )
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
        let p = self.palette(cx);
        soft_chip(
            id,
            label,
            active,
            false,
            &p,
            cx.listener(move |app, _, _, cx| {
                app.send(Command::SelectUsbPort { name: port.clone() });
                cx.notify();
            }),
        )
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
                let cat = acts
                    .first()
                    .map(|a| crate::kinds::kind_colour(&a.kind, p.dark))
                    .unwrap_or(p.accent);
                let cat_hsla: Hsla = rgb(cat).into();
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
                                    a: if p.dark { 0.16 } else { 0.14 },
                                    ..cat_hsla
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(Icon::new(*icon).size(px(16.)).text_color(rgb(cat))),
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
            let next = hud.clone();
            TabBar::new("hud-toggle-osd")
                .segmented()
                .small()
                .selected_index(usize::from(osd_on))
                .on_click(cx.listener(move |app, index: &usize, _, cx| {
                    let mut cfg = next.clone();
                    cfg.osd_enabled = *index == 1;
                    app.send(Command::SetHudSettings { settings: cfg });
                    cx.notify();
                }))
                .children(["Off", "On"])
        };

        let toggle_cheat = {
            let next = hud.clone();
            TabBar::new("hud-toggle-cheat")
                .segmented()
                .small()
                .selected_index(usize::from(cheat_on))
                .on_click(cx.listener(move |app, index: &usize, _, cx| {
                    let mut cfg = next.clone();
                    cfg.cheat_sheet_on_layer_switch = *index == 1;
                    app.send(Command::SetHudSettings { settings: cfg });
                    cx.notify();
                }))
                .children(["Off", "On"])
        };

        let pos_chips = h_flex()
            .gap_1p5()
            .flex_wrap()
            .children(HudPosition::ALL.map(|pos| {
                let active = hud.position == pos;
                let mut next = hud.clone();
                next.position = pos;
                soft_chip(
                    format!("hud-pos-{}", pos.as_str()),
                    pos.label(),
                    active,
                    false,
                    &p,
                    cx.listener(move |app, _, _, cx| {
                        app.send(Command::SetHudSettings {
                            settings: next.clone(),
                        });
                        cx.notify();
                    }),
                )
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
                    .child(
                        h_flex().child(
                            Button::new("open-guide-settings")
                                .small()
                                .outline()
                                .icon(AssetIcon::CircleQuestionMark)
                                .label("Quick Start Guide")
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.open_guide_dialog(window, cx);
                                })),
                        ),
                    ),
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
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap_2()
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
                                        app.message = Some((
                                            Level::Error,
                                            "Connect the pad to switch hosts.".into(),
                                        ));
                                    }
                                    cx.notify();
                                },
                            ))
                            .child({
                                let pairing = self.snapshot.device.pairing == Some(true);
                                let label = if pairing {
                                    "Cancel pairing mode"
                                } else {
                                    "Enter Bluetooth pairing mode"
                                };
                                self.small_button("ble-pair-mode", label, cx, move |app, cx| {
                                    if app.snapshot.serial.connected || app.snapshot.ble.connected {
                                        let line = if pairing { "PAIR:CANCEL" } else { "PAIR" };
                                        app.send(Command::SendCommand { line: line.into() });
                                    } else {
                                        app.message = Some((
                                            Level::Error,
                                            "Connect the pad to manage Bluetooth pairing.".into(),
                                        ));
                                    }
                                    cx.notify();
                                })
                            }),
                    )
                    .child(muted_text(
                        &p,
                        "Or hold B1 + B2 for 3 s on the pad (60 s window). Hold B1 + B8 for 5 s to forget all bonds.",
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
                        .gap_1p5()
                        .flex_wrap()
                        .children(monitor.inputs.iter().map(|opt| {
                            let mon_id = monitor.id.clone();
                            let code = opt.code;
                            let label = opt.label.clone();
                            let is_current = monitor.current_input == Some(code);
                            soft_chip(
                                format!("mon-test-{}-{code:02x}", monitor.id),
                                format!("Switch to {} (0x{code:02X})", opt.label),
                                is_current,
                                false,
                                &p,
                                cx.listener(move |app, _, _, cx| {
                                    app.send(Command::TestMonitorInput {
                                        monitor_id: Some(mon_id.clone()),
                                        code,
                                        label: Some(label.clone()),
                                    });
                                    cx.notify();
                                }),
                            )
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
            .gap_1p5()
            .flex_wrap()
            .child(soft_chip(
                "auto-mon-any",
                "Auto (first)",
                chosen_mon.is_none(),
                false,
                &p,
                cx.listener(|app, _, _, cx| {
                    let mut next = app.snapshot.monitor_auto_switch.clone();
                    next.monitor_id = None;
                    app.send(Command::SetMonitorAutoSwitch { config: next });
                    cx.notify();
                }),
            ))
            .children(monitors.iter().map(|monitor| {
                let mon_id = monitor.id.clone();
                let selected = chosen_mon == Some(mon_id.as_str());
                soft_chip(
                    format!("auto-mon-{}", monitor.id),
                    monitor.name.clone(),
                    selected,
                    false,
                    &p,
                    cx.listener(move |app, _, _, cx| {
                        let mut next = app.snapshot.monitor_auto_switch.clone();
                        next.monitor_id = Some(mon_id.clone());
                        app.send(Command::SetMonitorAutoSwitch { config: next });
                        cx.notify();
                    }),
                )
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
            .gap_1p5()
            .flex_wrap()
            .children(target_options.into_iter().map(|(code, label)| {
                let selected = auto.target_input == Some(code);
                soft_chip(
                    format!("auto-in-{code:02x}"),
                    format!("{label} (0x{code:02X})"),
                    selected,
                    false,
                    &p,
                    cx.listener(move |app, _, _, cx| {
                        let mut next = app.snapshot.monitor_auto_switch.clone();
                        next.target_input = Some(code);
                        next.target_label = Some(label.clone());
                        app.send(Command::SetMonitorAutoSwitch { config: next });
                        cx.notify();
                    }),
                )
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
