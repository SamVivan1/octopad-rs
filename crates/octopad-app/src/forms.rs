//! The payload form of each action kind, shown under the kind picker.
//!
//! Forms render `snapshot.active_button` and answer every edit with a single
//! `SetAction` that replaces the whole action. The only state kept here is
//! widget state: one text input per (trigger, row, field).

use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable as _, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::*;
use octopad_core::config::{MEDIA_KEYS, SYSTEM_ACTION_PRESETS};
use octopad_core::ha::service_fields::{self, FieldType, ServiceField};
use octopad_core::platform::keys::key_from_press;
use octopad_core::snapshot::{AppEntry, HaEntity};
use octopad_core::{Action, Command, Level, Trigger};
use serde_json::{Value, json};

use crate::app::{OctoPadApp, WhenExt};
use crate::pages::{Page, segmented_control, soft_chip};
use crate::theme::Palette;

const MODIFIERS: [(&str, &str); 4] = [
    ("ctrl", "Ctrl"),
    ("alt", "Alt"),
    ("shift", "Shift"),
    ("super", "Win"),
];

/// Which action a recording fills: layer, button, trigger and row.
type RecordTarget = (u8, u8, Trigger, usize);

/// A shortcut being recorded. Dropping it gives the keyboard back.
pub(crate) struct Recording {
    target: RecordTarget,
    _keys: Subscription,
}

/// What a key press means while a shortcut is recorded.
#[derive(Debug, PartialEq)]
enum Recorded {
    Cancel,
    Unsupported,
    Shortcut {
        modifiers: Vec<&'static str>,
        key: String,
    },
}

fn record(stroke: &Keystroke) -> Recorded {
    let held = &stroke.modifiers;
    if stroke.key == "escape" && !held.modified() {
        return Recorded::Cancel;
    }
    let Some((key, shifted)) = key_from_press(&stroke.key) else {
        return Recorded::Unsupported;
    };
    let modifiers = MODIFIERS
        .iter()
        .map(|(name, _)| *name)
        .filter(|name| match *name {
            "ctrl" => held.control,
            "alt" => held.alt,
            "shift" => held.shift || shifted,
            _ => held.platform,
        })
        .collect();
    Recorded::Shortcut { modifiers, key }
}

/// How a text field's value is written into the action.
#[derive(Clone, Copy)]
enum FieldKind {
    Text,
    Number,
}

/// Applications whose name contains every word of `query`, ignoring case.
pub(crate) fn filter_apps<'a>(apps: &'a [AppEntry], query: &str) -> Vec<&'a AppEntry> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    apps.iter()
        .filter(|app| {
            let name = app.name.to_lowercase();
            words.iter().all(|word| name.contains(word.as_str()))
        })
        .collect()
}

/// Entities of `domain` (all when `None`) whose friendly name or id contains
/// every word of `query`, ignoring case.
pub(crate) fn filter_entities<'a>(
    entities: &'a [HaEntity],
    query: &str,
    domain: Option<&str>,
) -> Vec<&'a HaEntity> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    entities
        .iter()
        .filter(|entity| domain.is_none_or(|d| entity.domain == d))
        .filter(|entity| {
            let haystack = format!("{} {}", entity.friendly_name, entity.entity_id).to_lowercase();
            words.iter().all(|word| haystack.contains(word.as_str()))
        })
        .collect()
}

/// How many matches the picker shows at once.
const PICKER_ROWS: usize = 8;

/// One row of a picker list. Long names wrap instead of being cut off, and a
/// tooltip repeats the full text, because the tail is often what matters.
fn pick_row(
    id: String,
    title: String,
    sub: Option<String>,
    chosen: bool,
    p: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let accent: Hsla = p.accent().into();
    let full = match &sub {
        Some(sub) => format!("{title}\n{sub}"),
        None => title.clone(),
    };
    let row = v_flex()
        .id(SharedString::from(id))
        .w_full()
        .px_2()
        .py_1()
        .gap_0p5()
        .rounded_md()
        .cursor_pointer()
        .border_1()
        .border_color(if chosen { accent } else { hsla(0., 0., 0., 0.) })
        .bg(if chosen {
            Hsla { a: 0.18, ..accent }
        } else {
            hsla(0., 0., 0., 0.)
        })
        .hover(|style| style.bg(p.border()))
        .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
        .on_click(on_click)
        .child(div().text_sm().text_color(p.text()).child(title));
    match sub {
        Some(sub) => row
            .child(div().text_xs().text_color(p.muted()).child(sub))
            .into_any_element(),
        None => row.into_any_element(),
    }
}

/// The services to offer: those of the chosen entity, else of its domain.
fn services_for(entities: &[HaEntity], entity_id: &str, domain: &str) -> Vec<String> {
    let by_entity = entities.iter().find(|e| e.entity_id == entity_id);
    let by_domain = || {
        entities
            .iter()
            .find(|e| !domain.is_empty() && e.domain == domain)
    };
    by_entity
        .or_else(by_domain)
        .map(|e| e.services.clone())
        .unwrap_or_default()
}

fn note(p: &Palette, text: &'static str) -> impl IntoElement {
    div().text_xs().text_color(p.muted()).child(text)
}

fn set_field(action: &mut Action, field: &str, text: &str, kind: FieldKind) -> bool {
    match kind {
        FieldKind::Text => {
            action.fields.insert(field.into(), json!(text));
            true
        }
        FieldKind::Number => match text.trim().parse::<f64>() {
            Ok(number) if number.is_finite() => {
                action.fields.insert(field.into(), json!(number));
                true
            }
            _ => false,
        },
    }
}

impl OctoPadApp {
    /// Read the action at `(trigger, index)` from the snapshot, let `edit`
    /// change it, and send it back. `edit` returns false to send nothing.
    pub(crate) fn edit_action(
        &self,
        trigger: Trigger,
        index: usize,
        edit: impl FnOnce(&mut Action) -> bool,
    ) {
        let mut actions = self.snapshot.active_button.actions(trigger);
        let Some(action) = actions.get_mut(index) else {
            return;
        };
        if edit(action) {
            self.send(Command::SetAction {
                trigger,
                index,
                action: action.clone(),
            });
        }
    }

    fn record_target(&self, trigger: Trigger, index: usize) -> RecordTarget {
        (
            self.snapshot.mode_index,
            self.snapshot.selected_button,
            trigger,
            index,
        )
    }

    /// Take the next key combination for the shortcut at `(trigger, index)`.
    /// The keys are caught before the window's own shortcuts see them.
    fn start_recording(
        &mut self,
        trigger: Trigger,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A focused field would not show the recorded key.
        window.focus(&self.focus, cx);
        let app = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, _, cx| {
            let taken = app
                .update(cx, |app, cx| app.record_press(&event.keystroke, cx))
                .unwrap_or(false);
            if taken {
                cx.stop_propagation();
            }
        });
        self.recording = Some(Recording {
            target: self.record_target(trigger, index),
            _keys: keys,
        });
    }

    /// Use a key press for the recording; false when it is not for it.
    fn record_press(&mut self, stroke: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(target) = self.recording.as_ref().map(|recording| recording.target) else {
            return false;
        };
        let (_, _, trigger, index) = target;
        // The user, or the pad's layer, moved on to something else.
        let still_there = self.page == Page::Buttons
            && self.asking.is_none()
            && self.trigger_tab == trigger
            && self.record_target(trigger, index) == target
            && self
                .snapshot
                .active_button
                .actions(trigger)
                .get(index)
                .is_some_and(|action| action.kind == "shortcut");
        cx.notify();
        if !still_there {
            self.recording = None;
            return false;
        }
        match record(stroke) {
            Recorded::Cancel => self.recording = None,
            Recorded::Unsupported => {
                self.message = Some((
                    Level::Warning,
                    format!("A shortcut cannot use the key \"{}\".", stroke.key),
                ));
            }
            Recorded::Shortcut { modifiers, key } => {
                self.recording = None;
                self.edit_action(trigger, index, |action| {
                    action.fields.insert("modifiers".into(), json!(modifiers));
                    action.fields.insert("key".into(), json!(key));
                    true
                });
            }
        }
        true
    }

    fn record_button(
        &self,
        trigger: Trigger,
        index: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self
            .recording
            .as_ref()
            .is_some_and(|recording| recording.target == self.record_target(trigger, index));
        let button = Button::new(format!("f-{}-{index}-record", trigger.as_str()))
            .small()
            .label(if active {
                "Press the keys… (Esc cancels)"
            } else {
                "Record shortcut"
            })
            .on_click(cx.listener(move |app, _, window, cx| {
                if active {
                    app.recording = None;
                } else {
                    app.start_recording(trigger, index, window, cx);
                }
                cx.notify();
            }));
        if active {
            button.primary()
        } else {
            button.outline()
        }
    }

    fn chip(
        &self,
        id: String,
        label: impl Into<SharedString>,
        active: bool,
        at: (Trigger, usize),
        cx: &mut Context<Self>,
        edit: impl Fn(&mut Action) -> bool + 'static,
    ) -> AnyElement {
        let p = self.palette(cx);
        let (trigger, index) = at;
        soft_chip(
            id,
            label,
            active,
            false,
            &p,
            cx.listener(move |app, _, _, cx| {
                app.edit_action(trigger, index, &edit);
                cx.notify();
            }),
        )
    }

    fn chip_flex(
        &self,
        id: String,
        label: impl Into<SharedString>,
        active: bool,
        at: (Trigger, usize),
        cx: &mut Context<Self>,
        edit: impl Fn(&mut Action) -> bool + 'static,
    ) -> AnyElement {
        let p = self.palette(cx);
        let (trigger, index) = at;
        soft_chip(
            id,
            label,
            active,
            true,
            &p,
            cx.listener(move |app, _, _, cx| {
                app.edit_action(trigger, index, &edit);
                cx.notify();
            }),
        )
    }

    fn inline_row(
        &self,
        label: impl Into<SharedString>,
        control: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette(cx);
        h_flex()
            .w_full()
            .items_center()
            .gap_2()
            .child(div().text_xs().text_color(p.muted()).child(label.into()))
            .child(div().flex_1())
            .child(control)
            .into_any_element()
    }

    fn text_field(
        &self,
        at: (Trigger, usize),
        field: &'static str,
        value: &str,
        kind: FieldKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (trigger, index) = at;
        let key = format!("{}:{index}:{field}", trigger.as_str());
        let existing = self.field_inputs.borrow().get(&key).cloned();
        let input = match existing {
            Some(input) => input,
            None => {
                let input = cx.new(|cx| InputState::new(window, cx));
                let subscription =
                    cx.subscribe(&input, move |app, input, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) {
                            let text = input.read(cx).value().to_string();
                            app.edit_action(trigger, index, |action| {
                                set_field(action, field, &text, kind)
                            });
                        }
                    });
                self.field_subs.borrow_mut().push(subscription);
                self.field_inputs.borrow_mut().insert(key, input.clone());
                input
            }
        };
        let typing = input.read(cx).focus_handle(cx).is_focused(window);
        if !typing && input.read(cx).value().as_ref() != value {
            input.update(cx, |state, cx| {
                state.set_value(value.to_string(), window, cx)
            });
        }
        Input::new(&input).into_any_element()
    }

    fn data_field(
        &self,
        at: (Trigger, usize),
        field: &'static ServiceField,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Option<String>) {
        let (trigger, index) = at;
        let key = format!("{}:{index}:data:{}", trigger.as_str(), field.key);
        let existing = self.field_inputs.borrow().get(&key).cloned();
        let input = match existing {
            Some(input) => input,
            None => {
                let input = cx.new(|cx| InputState::new(window, cx));
                let subscription =
                    cx.subscribe(&input, move |app, input, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) {
                            let text = input.read(cx).value().to_string();
                            if let Ok(encoded) = service_fields::encode(field, &text) {
                                app.edit_action(trigger, index, |action| {
                                    service_fields::set_data(action, field.key, encoded);
                                    true
                                });
                            }
                        }
                    });
                self.field_subs.borrow_mut().push(subscription);
                self.field_inputs.borrow_mut().insert(key, input.clone());
                input
            }
        };
        let typing = input.read(cx).focus_handle(cx).is_focused(window);
        if !typing && input.read(cx).value().as_ref() != value {
            input.update(cx, |state, cx| {
                state.set_value(value.to_string(), window, cx)
            });
        }
        let current = input.read(cx).value().to_string();
        let error = service_fields::encode(field, &current).err();
        (Input::new(&input).into_any_element(), error)
    }

    fn data_json_field(
        &self,
        at: (Trigger, usize),
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Option<String>) {
        let (trigger, index) = at;
        let key = format!("{}:{index}:data-json", trigger.as_str());
        let existing = self.field_textareas.borrow().get(&key).cloned();
        let input = match existing {
            Some(input) => input,
            None => {
                let input = cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .auto_grow(3, 10)
                        .placeholder(r#"{"brightness_pct": 40}"#)
                });
                let subscription =
                    cx.subscribe(&input, move |app, input, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) {
                            let text = input.read(cx).value().to_string();
                            if let Ok(parsed) = service_fields::parse_data_text(&text) {
                                app.edit_action(trigger, index, |action| {
                                    match parsed {
                                        Some(map) if !map.is_empty() => {
                                            action.fields.insert("data".into(), Value::Object(map));
                                        }
                                        _ => {
                                            action.fields.remove("data");
                                        }
                                    }
                                    true
                                });
                            }
                        }
                    });
                self.field_subs.borrow_mut().push(subscription);
                self.field_textareas.borrow_mut().insert(key, input.clone());
                input
            }
        };
        let typing = input.read(cx).focus_handle(cx).is_focused(window);
        if !typing && input.read(cx).value().as_ref() != value {
            input.update(cx, |state, cx| {
                state.set_value(value.to_string(), window, cx)
            });
        }
        let current = input.read(cx).value().to_string();
        let error = service_fields::parse_data_text(&current).err();
        (Textarea::new(&input).into_any_element(), error)
    }

    /// The Home Assistant service form: pick an entity, then a service.
    fn home_assistant_form(
        &self,
        trigger: Trigger,
        index: usize,
        action: &Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette(cx);
        let ha = &self.snapshot.ha;
        let id = |part: &str| format!("f-{}-{index}-ha-{part}", trigger.as_str());
        let entity_id = action.str_field("entityId").to_string();
        let current = if !ha.configured {
            "Home Assistant not configured (Settings)".to_string()
        } else if entity_id.is_empty() {
            "No entity selected".to_string()
        } else {
            match action.str_field("friendlyName") {
                "" => entity_id.clone(),
                name => format!("{name} ({entity_id})"),
            }
        };
        let query = self.ha_filter.read(cx).value().to_string();
        let matches = filter_entities(&ha.entities, &query, self.ha_domain.as_deref());
        let total = matches.len();
        let rows = matches
            .into_iter()
            .take(PICKER_ROWS)
            .map(|entity| {
                let chosen = entity.entity_id == entity_id;
                let picked = entity.clone();
                pick_row(
                    id(&format!("entity-{}", entity.entity_id)),
                    entity.friendly_name.clone(),
                    Some(format!("{} · {}", entity.domain, entity.entity_id)),
                    chosen,
                    &p,
                    cx.listener(move |app, _, _, cx| {
                        let picked = picked.clone();
                        app.edit_action(trigger, index, |action| {
                            action
                                .fields
                                .insert("entityId".into(), json!(picked.entity_id));
                            action.fields.insert("domain".into(), json!(picked.domain));
                            action
                                .fields
                                .insert("service".into(), json!(picked.default_service));
                            action
                                .fields
                                .insert("friendlyName".into(), json!(picked.friendly_name));
                            action.fields.remove("data");
                            true
                        });
                        cx.notify();
                    }),
                )
            })
            .collect::<Vec<_>>();
        let mut domains: Vec<&str> = ha.entities.iter().map(|e| e.domain.as_str()).collect();
        domains.dedup();
        let domain_chip = |name: Option<&str>, cx: &mut Context<Self>| {
            let on = self.ha_domain.as_deref() == name;
            let owned = name.map(str::to_string);
            soft_chip(
                id(&format!("domain-{}", name.unwrap_or("all"))),
                name.unwrap_or("All").to_string(),
                on,
                false,
                &p,
                cx.listener(move |app, _, _, cx| {
                    app.ha_domain = owned.clone();
                    cx.notify();
                }),
            )
        };
        let chips = h_flex()
            .gap_1p5()
            .flex_wrap()
            .child(domain_chip(None, cx))
            .children(
                domains
                    .into_iter()
                    .map(|domain| domain_chip(Some(domain), cx))
                    .collect::<Vec<_>>(),
            );
        let summary = if total > PICKER_ROWS {
            format!("{total} matches, showing {PICKER_ROWS}: type to narrow")
        } else {
            format!("{total} entities")
        };
        let reload = Button::new(id("reload"))
            .ghost()
            .xsmall()
            .icon(AssetIcon::RefreshCw)
            .label("Reload entities")
            .on_click(cx.listener(|app, _, _, cx| {
                app.send(Command::ReloadEntities { force: true });
                cx.notify();
            }));
        let services = services_for(
            &self.snapshot.ha.entities,
            &entity_id,
            action.str_field("domain"),
        );
        let service = action.str_field("service").to_string();
        let service_chips = h_flex()
            .gap_1()
            .flex_wrap()
            .children(services.into_iter().map(|name| {
                let on = service == name;
                let label = name.clone();
                self.chip(
                    id(&format!("svc-{name}")),
                    label,
                    on,
                    (trigger, index),
                    cx,
                    move |action| {
                        let changed = action.str_field("service") != name;
                        action.fields.insert("service".into(), json!(name));
                        if changed {
                            action.fields.remove("data");
                        }
                        true
                    },
                )
            }));
        let domain = service_fields::action_domain(action);
        let service_def_fields = service_fields::fields_for(&domain, &service);
        let data_obj = action.fields.get("data").and_then(Value::as_object);
        let mut param_rows: Vec<AnyElement> = Vec::new();
        for field in service_def_fields {
            let label = if field.required {
                format!("{} (needed)", field.label)
            } else {
                field.label.to_string()
            };
            let current_val = data_obj.and_then(|map| map.get(field.key));
            let display_val = current_val
                .map(|v| service_fields::display(field, v))
                .unwrap_or_default();
            match field.kind {
                FieldType::Bool => {
                    let entity = cx.entity();
                    let seg = segmented_control(
                        id(&format!("data-{}", field.key)),
                        vec![
                            ("True".to_string(), display_val == "true", None),
                            ("False".to_string(), display_val == "false", None),
                        ],
                        false,
                        &p,
                        move |idx, _, cx| {
                            let bool_val = idx == 0;
                            let was_active = (bool_val && display_val == "true")
                                || (!bool_val && display_val == "false");
                            entity.update(cx, |app, cx| {
                                app.edit_action(trigger, index, |action| {
                                    let next = if was_active {
                                        None
                                    } else {
                                        Some(json!(bool_val))
                                    };
                                    service_fields::set_data(action, field.key, next);
                                    true
                                });
                                cx.notify();
                            });
                        },
                    );
                    param_rows.push(self.inline_row(label, seg, cx));
                }
                FieldType::Choice(choices) => {
                    let row = h_flex()
                        .gap_1()
                        .flex_wrap()
                        .children(choices.iter().map(|opt| {
                            let opt = *opt;
                            let active = display_val == opt;
                            self.chip(
                                id(&format!("data-{}-{opt}", field.key)),
                                opt,
                                active,
                                (trigger, index),
                                cx,
                                move |action| {
                                    let next = if active { None } else { Some(json!(opt)) };
                                    service_fields::set_data(action, field.key, next);
                                    true
                                },
                            )
                        }));
                    param_rows.push(self.field_row(label, row, cx));
                }
                FieldType::Text
                | FieldType::Integer { .. }
                | FieldType::Number { .. }
                | FieldType::Rgb => {
                    let (input, err) =
                        self.data_field((trigger, index), field, &display_val, window, cx);
                    let mut content = v_flex().gap_1().child(input);
                    if let Some(msg) = err {
                        content =
                            content.child(div().text_xs().text_color(p.color(p.warn)).child(msg));
                    }
                    param_rows.push(self.field_row(label, content, cx));
                }
            }
        }
        let missing = service_fields::missing_required(action, &domain, &service);
        let missing_note = (!missing.is_empty()).then(|| {
            div()
                .text_xs()
                .text_color(p.color(p.warn))
                .child(format!("Home Assistant needs: {}", missing.join(", ")))
        });
        let json_text = service_fields::data_text(action);
        let (json_input, json_err) = self.data_json_field((trigger, index), &json_text, window, cx);
        let entity_field = self.text_field(
            (trigger, index),
            "entityId",
            action.str_field("entityId"),
            FieldKind::Text,
            window,
            cx,
        );
        let service_field = self.text_field(
            (trigger, index),
            "service",
            action.str_field("service"),
            FieldKind::Text,
            window,
            cx,
        );
        let mut json_col = v_flex().gap_1().child(json_input);
        if let Some(msg) = json_err {
            json_col = json_col.child(div().text_xs().text_color(p.color(p.warn)).child(msg));
        }
        let mut form = v_flex()
            .gap_2()
            .child(div().text_sm().text_color(p.text()).child(current))
            .child(self.field_row("Find an entity", Input::new(&self.ha_filter), cx))
            .child(chips)
            .child(
                v_flex()
                    .rounded_md()
                    .border_1()
                    .border_color(p.border())
                    .bg(p.panel())
                    .children(rows),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(div().text_xs().text_color(p.muted()).child(summary))
                    .child(reload),
            )
            .child(self.field_row("Service", service_chips, cx))
            .when(!param_rows.is_empty(), |form| {
                form.children(param_rows).child(note(
                    &p,
                    "Fields are sent with the service call. Changing the service clears them.",
                ))
            });
        if let Some(warning) = missing_note {
            form = form.child(warning);
        }
        form.child(h_flex().child(self.advanced_toggle(id("advanced"), cx)))
            .when(self.advanced, |form| {
                form.child(self.field_row("Entity id (manual)", entity_field, cx))
                    .child(self.field_row("Service (manual)", service_field, cx))
                    .child(self.field_row("Service data (JSON)", json_col, cx))
            })
            .into_any_element()
    }

    /// Show or hide the fields most people never need.
    fn advanced_toggle(&self, id: String, cx: &mut Context<Self>) -> impl IntoElement {
        Button::new(id)
            .ghost()
            .xsmall()
            .icon(if self.advanced {
                IconName::ChevronUp
            } else {
                IconName::ChevronDown
            })
            .label(if self.advanced {
                "Less options"
            } else {
                "More options"
            })
            .on_click(cx.listener(|app, _, _, cx| {
                app.advanced = !app.advanced;
                cx.notify();
            }))
    }

    fn field_row(
        &self,
        label: impl Into<SharedString>,
        field: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette(cx);
        v_flex()
            .gap_1()
            .child(div().text_xs().text_color(p.muted()).child(label.into()))
            .child(field)
            .into_any_element()
    }

    fn custom_textarea(
        &self,
        at: (Trigger, usize),
        field: &'static str,
        placeholder: &'static str,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (trigger, index) = at;
        let key = format!("{}:{index}:ta:{field}", trigger.as_str());
        let existing = self.field_textareas.borrow().get(&key).cloned();
        let input = match existing {
            Some(input) => input,
            None => {
                let input = cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .auto_grow(3, 10)
                        .placeholder(placeholder)
                });
                let subscription =
                    cx.subscribe(&input, move |app, input, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) {
                            let text = input.read(cx).value().to_string();
                            app.edit_action(trigger, index, |action| {
                                action.fields.insert(field.into(), json!(text));
                                true
                            });
                        }
                    });
                self.field_subs.borrow_mut().push(subscription);
                self.field_textareas.borrow_mut().insert(key, input.clone());
                input
            }
        };
        let typing = input.read(cx).focus_handle(cx).is_focused(window);
        if !typing && input.read(cx).value().as_ref() != value {
            input.update(cx, |state, cx| {
                state.set_value(value.to_string(), window, cx)
            });
        }
        Textarea::new(&input).into_any_element()
    }

    fn custom_text_input(
        &self,
        key: String,
        value: &str,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_change: impl Fn(&OctoPadApp, String) + 'static,
    ) -> AnyElement {
        let existing = self.field_inputs.borrow().get(&key).cloned();
        let input = match existing {
            Some(input) => input,
            None => {
                let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
                let subscription =
                    cx.subscribe(&input, move |app, input, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) {
                            let text = input.read(cx).value().to_string();
                            on_change(app, text);
                        }
                    });
                self.field_subs.borrow_mut().push(subscription);
                self.field_inputs.borrow_mut().insert(key, input.clone());
                input
            }
        };
        let typing = input.read(cx).focus_handle(cx).is_focused(window);
        if !typing && input.read(cx).value().as_ref() != value {
            input.update(cx, |state, cx| {
                state.set_value(value.to_string(), window, cx)
            });
        }
        Input::new(&input).into_any_element()
    }

    /// The form for one action row.
    pub(crate) fn action_form(
        &self,
        trigger: Trigger,
        index: usize,
        action: &Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette(cx);
        let id = |part: &str| format!("f-{}-{index}-{part}", trigger.as_str());
        match action.kind.as_str() {
            "shortcut" => {
                let selected = action.strings_field("modifiers");
                let chips =
                    h_flex()
                        .gap_1()
                        .flex_wrap()
                        .children(MODIFIERS.iter().map(|(name, label)| {
                            let name = *name;
                            let on = selected.iter().any(|m| m == name);
                            self.chip(id(name), *label, on, (trigger, index), cx, move |action| {
                                let mut mods = action.strings_field("modifiers");
                                if let Some(at) = mods.iter().position(|m| m == name) {
                                    mods.remove(at);
                                } else {
                                    mods.push(name.to_string());
                                }
                                let ordered: Vec<&str> = MODIFIERS
                                    .iter()
                                    .map(|(n, _)| *n)
                                    .filter(|n| mods.iter().any(|m| m == n))
                                    .collect();
                                action.fields.insert("modifiers".into(), json!(ordered));
                                true
                            })
                            .into_any_element()
                        }));
                let key = self.text_field(
                    (trigger, index),
                    "key",
                    action.str_field("key"),
                    FieldKind::Text,
                    window,
                    cx,
                );
                v_flex()
                    .gap_2()
                    .child(self.record_button(trigger, index, cx))
                    .when(cfg!(windows), |form| {
                        form.child(note(
                            &p,
                            "Windows keeps most Win combinations for itself: record the rest, then click Win.",
                        ))
                    })
                    .child(self.field_row("Modifiers", chips, cx))
                    .child(self.field_row("Key", key, cx))
                    .child(note(&p, "e.g. A–Z, F1–F24, ENTER, SPACE, arrows"))
                    .into_any_element()
            }
            "text" => {
                let input = self.text_field(
                    (trigger, index),
                    "text",
                    action.str_field("text"),
                    FieldKind::Text,
                    window,
                    cx,
                );
                self.field_row("Text to type", input, cx).into_any_element()
            }
            "clipboard_paste" => {
                let text = self.custom_textarea(
                    (trigger, index),
                    "text",
                    "Paste or type a long snippet, multiline text, or emoji...",
                    action.str_field("text"),
                    window,
                    cx,
                );
                let restore = action
                    .fields
                    .get("restoreClipboard")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let press_enter = action
                    .fields
                    .get("pressEnter")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let ctrl_shift_v = action
                    .str_field("pasteShortcut")
                    .eq_ignore_ascii_case("ctrl_shift_v");
                let toggles = h_flex()
                    .gap_1()
                    .flex_wrap()
                    .child(self.chip(
                        id("restore"),
                        "Restore clipboard",
                        restore,
                        (trigger, index),
                        cx,
                        move |action| {
                            action
                                .fields
                                .insert("restoreClipboard".into(), json!(!restore));
                            true
                        },
                    ))
                    .child(self.chip(
                        id("enter"),
                        "Press Enter",
                        press_enter,
                        (trigger, index),
                        cx,
                        move |action| {
                            action
                                .fields
                                .insert("pressEnter".into(), json!(!press_enter));
                            true
                        },
                    ));
                let entity = cx.entity();
                let shortcuts = segmented_control(
                    id("paste-shortcut"),
                    vec![
                        ("Ctrl+V".to_string(), !ctrl_shift_v, None),
                        ("Ctrl+Shift+V".to_string(), ctrl_shift_v, None),
                    ],
                    true,
                    &p,
                    move |idx, _, cx| {
                        let val = if idx == 1 { "ctrl_shift_v" } else { "ctrl_v" };
                        entity.update(cx, |app, cx| {
                            app.edit_action(trigger, index, |action| {
                                action.fields.insert("pasteShortcut".into(), json!(val));
                                true
                            });
                            cx.notify();
                        });
                    },
                );
                v_flex()
                    .gap_2p5()
                    .child(self.field_row("Text to paste", text, cx))
                    .child(toggles)
                    .child(h_flex().child(self.advanced_toggle(id("advanced"), cx)))
                    .when(self.advanced, |form| {
                        form.child(self.field_row("Paste shortcut", shortcuts, cx))
                    })
                    .into_any_element()
            }
            "media" => {
                let current = action.str_field("mediaKey").to_string();
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .children(MEDIA_KEYS.iter().map(|(key, label)| {
                        let key = *key;
                        self.chip(
                            id(key),
                            *label,
                            current == key,
                            (trigger, index),
                            cx,
                            move |action| {
                                action.fields.insert("mediaKey".into(), json!(key));
                                true
                            },
                        )
                        .into_any_element()
                    }))
                    .into_any_element()
            }
            "system_action" => {
                let current = action.str_field("presetId").to_string();
                v_flex()
                    .gap_2()
                    .children(["Audio", "System", "Media"].iter().map(|category| {
                        let chips = h_flex().gap_1().flex_wrap().children(
                            SYSTEM_ACTION_PRESETS
                                .iter()
                                .filter(|(_, _, c)| c == category)
                                .map(|(preset, name, _)| {
                                    let (preset, name) = (*preset, *name);
                                    self.chip(
                                        id(preset),
                                        name,
                                        current == preset,
                                        (trigger, index),
                                        cx,
                                        move |action| {
                                            action.fields.insert("presetId".into(), json!(preset));
                                            action.fields.insert("presetName".into(), json!(name));
                                            true
                                        },
                                    )
                                    .into_any_element()
                                }),
                        );
                        self.field_row(*category, chips, cx).into_any_element()
                    }))
                    .into_any_element()
            }
            "launch_app" => {
                let path = self.text_field(
                    (trigger, index),
                    "desktopId",
                    action.str_field("desktopId"),
                    FieldKind::Text,
                    window,
                    cx,
                );
                let name = self.text_field(
                    (trigger, index),
                    "appName",
                    action.str_field("appName"),
                    FieldKind::Text,
                    window,
                    cx,
                );
                let query = self.app_filter.read(cx).value().to_string();
                let matches = filter_apps(&self.snapshot.apps, &query);
                let total = matches.len();
                let rows = matches
                    .into_iter()
                    .take(PICKER_ROWS)
                    .map(|app| {
                        let (path, name) = (app.id.clone(), app.name.clone());
                        let chosen = action.str_field("desktopId") == path;
                        pick_row(
                            id(&format!("app-{path}")),
                            app.name.clone(),
                            None,
                            chosen,
                            &p,
                            cx.listener(move |app, _, _, cx| {
                                let (path, name) = (path.clone(), name.clone());
                                app.edit_action(trigger, index, |action| {
                                    action.fields.insert("desktopId".into(), json!(path));
                                    action.fields.insert("appName".into(), json!(name));
                                    true
                                });
                                cx.notify();
                            }),
                        )
                    })
                    .collect::<Vec<_>>();
                let summary = if total > PICKER_ROWS {
                    format!("{total} matches, showing {PICKER_ROWS}: type to narrow")
                } else {
                    format!("{total} applications")
                };
                let rescan = Button::new(id("rescan"))
                    .ghost()
                    .xsmall()
                    .icon(AssetIcon::RefreshCw)
                    .label("Rescan Start Menu")
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.send(Command::RescanApps);
                        cx.notify();
                    }));
                let focus_if_running = action
                    .fields
                    .get("focusIfRunning")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let focus_tip = if cfg!(windows) {
                    "Prefers windows on the monitor under your cursor and restores minimized windows."
                } else {
                    "Prefers windows on your cursor's monitor where supported (falls back to launch on strict Wayland)."
                };
                let entity = cx.entity();
                let behavior = segmented_control(
                    id("launch-mode"),
                    vec![
                        (
                            "Focus existing".to_string(),
                            focus_if_running,
                            Some(focus_tip.to_string()),
                        ),
                        ("Always new".to_string(), !focus_if_running, None),
                    ],
                    true,
                    &p,
                    move |idx, _, cx| {
                        let focus = idx == 0;
                        entity.update(cx, |app, cx| {
                            app.edit_action(trigger, index, |action| {
                                action.fields.insert("focusIfRunning".into(), json!(focus));
                                true
                            });
                            cx.notify();
                        });
                    },
                );
                v_flex()
                    .gap_2()
                    .child(self.field_row(
                        "Pick an installed application",
                        Input::new(&self.app_filter),
                        cx,
                    ))
                    .child(
                        v_flex()
                            .rounded_md()
                            .border_1()
                            .border_color(p.border())
                            .bg(p.panel())
                            .children(rows),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().text_xs().text_color(p.muted()).child(summary))
                            .child(rescan),
                    )
                    .child(self.field_row("When already open", behavior, cx))
                    .child(h_flex().child(self.advanced_toggle(id("advanced"), cx)))
                    .when(self.advanced, |form| {
                        form.child(self.field_row("Shortcut or program path", path, cx))
                            .child(self.field_row("Application name", name, cx))
                    })
                    .into_any_element()
            }
            "open_url" => {
                use octopad_core::actions::url::normalize_and_validate_url;
                let raw = action.str_field("url");
                let validation_err = if raw.trim().is_empty() {
                    None
                } else {
                    normalize_and_validate_url(raw).err()
                };
                let url_input = self.custom_text_input(
                    format!("{}:{index}:open-url", trigger.as_str()),
                    raw,
                    "https://github.com or obsidian://open?vault=Work",
                    window,
                    cx,
                    move |app, text| {
                        app.edit_action(trigger, index, |action| {
                            action.fields.insert("url".into(), json!(text));
                            true
                        });
                    },
                );
                let mut col =
                    v_flex()
                        .gap_2()
                        .child(self.field_row("URL or deep link", url_input, cx));
                if let Some(msg) = validation_err {
                    col = col.child(div().text_xs().text_color(p.color(p.warn)).child(msg));
                }
                col.into_any_element()
            }
            "audio_output" => {
                let sinks = action.array_field("sinks");
                let is_chosen = |id: &str| {
                    sinks
                        .iter()
                        .any(|sink| sink.get("name").and_then(Value::as_str) == Some(id))
                };
                let outputs = &self.snapshot.audio_outputs;
                let chips = h_flex()
                    .gap_1()
                    .flex_wrap()
                    .children(outputs.iter().map(|output| {
                        let (device, label) = (output.id.clone(), output.name.clone());
                        let on = is_chosen(&device);
                        self.chip(
                            id(&device),
                            label.clone(),
                            on,
                            (trigger, index),
                            cx,
                            move |action| {
                                let mut sinks = action.array_field("sinks");
                                let at = sinks.iter().position(|sink| {
                                    sink.get("name").and_then(Value::as_str)
                                        == Some(device.as_str())
                                });
                                match at {
                                Some(at) => {
                                    sinks.remove(at);
                                }
                                None => sinks.push(
                                    json!({"name": device.clone(), "description": label.clone()}),
                                ),
                            }
                                action.fields.insert("sinks".into(), Value::Array(sinks));
                                true
                            },
                        )
                        .into_any_element()
                    }));
                let refresh = Button::new(id("refresh"))
                    .ghost()
                    .xsmall()
                    .icon(AssetIcon::RefreshCw)
                    .label("Refresh device list")
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.send(Command::RefreshAudioOutputs);
                        cx.notify();
                    }));
                v_flex()
                    .gap_2()
                    .child(self.field_row("Cycle through", chips, cx))
                    .child(note(&p, "Each press switches to the next chosen output."))
                    .child(refresh)
                    .into_any_element()
            }
            "monitor_input" => {
                use octopad_core::platform::monitor::{
                    COMMON_INPUTS, parse_vcp_code, standard_input_label,
                };

                let chosen_monitor = action.str_field("monitor").to_string();
                let monitors = &self.snapshot.monitors;
                let monitor_chips = h_flex()
                    .gap_1()
                    .flex_wrap()
                    .child(self.chip(
                        id("mon-auto"),
                        "Auto (first)",
                        chosen_monitor.is_empty(),
                        (trigger, index),
                        cx,
                        |action| {
                            action.fields.insert("monitor".into(), json!(""));
                            true
                        },
                    ))
                    .children(monitors.iter().map(|monitor| {
                        let mon_id = monitor.id.clone();
                        let on = chosen_monitor == mon_id;
                        self.chip(
                            id(&format!("mon-{mon_id}")),
                            monitor.name.clone(),
                            on,
                            (trigger, index),
                            cx,
                            move |action| {
                                action
                                    .fields
                                    .insert("monitor".into(), json!(mon_id.clone()));
                                true
                            },
                        )
                        .into_any_element()
                    }));

                let active_monitor = if chosen_monitor.is_empty() {
                    monitors.first()
                } else {
                    monitors.iter().find(|m| m.id == chosen_monitor)
                };
                let available_inputs: Vec<(u8, String)> = active_monitor
                    .filter(|m| !m.inputs.is_empty())
                    .map(|m| m.inputs.iter().map(|i| (i.code, i.label.clone())).collect())
                    .unwrap_or_else(|| {
                        COMMON_INPUTS
                            .iter()
                            .map(|(code, label)| (*code, (*label).to_string()))
                            .collect()
                    });

                let configured = action.array_field("inputs");
                let is_input_chosen = |code: u8| {
                    configured.iter().any(|item| {
                        item.as_object()
                            .and_then(|obj| obj.get("code"))
                            .and_then(parse_vcp_code)
                            == Some(code)
                    })
                };
                let input_chips =
                    h_flex()
                        .gap_1()
                        .flex_wrap()
                        .children(available_inputs.into_iter().map(|(code, label)| {
                            let on = is_input_chosen(code);
                            let display = format!("{label} (0x{code:02X})");
                            self.chip(
                                id(&format!("in-{code:02x}")),
                                display,
                                on,
                                (trigger, index),
                                cx,
                                move |action| {
                                    let mut inputs = action.array_field("inputs");
                                    let at = inputs.iter().position(|item| {
                                        item.as_object()
                                            .and_then(|obj| obj.get("code"))
                                            .and_then(parse_vcp_code)
                                            == Some(code)
                                    });
                                    match at {
                                        Some(at) => {
                                            inputs.remove(at);
                                        }
                                        None => {
                                            let label = if label.is_empty() {
                                                standard_input_label(code)
                                            } else {
                                                label.clone()
                                            };
                                            inputs.push(json!({"code": code, "label": label}));
                                        }
                                    }
                                    action.fields.insert("inputs".into(), Value::Array(inputs));
                                    true
                                },
                            )
                            .into_any_element()
                        }));

                let loading = self.snapshot.monitors_loading;
                let refresh = Button::new(id("refresh-monitors"))
                    .ghost()
                    .xsmall()
                    .icon(AssetIcon::RefreshCw)
                    .disabled(loading)
                    .label(if loading {
                        "Scanning monitors…"
                    } else {
                        "Refresh monitors"
                    })
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.send(Command::RefreshMonitors);
                        cx.notify();
                    }));

                v_flex()
                    .gap_2()
                    .child(self.field_row("Monitor", monitor_chips, cx))
                    .child(self.field_row("Input(s)", input_chips, cx))
                    .child(note(
                        &p,
                        "Pick 1 input to switch directly, or 2+ inputs to cycle on each press.",
                    ))
                    .child(refresh)
                    .into_any_element()
            }
            "monitor_brightness" => {
                use octopad_core::platform::monitor::{MonitorFeature, parse_percent_presets};

                let chosen_monitor = action.str_field("monitor").to_string();
                let monitors = &self.snapshot.monitors;
                let monitor_chips = h_flex()
                    .gap_1()
                    .flex_wrap()
                    .child(self.chip(
                        id("mb-auto"),
                        "Auto (first)",
                        chosen_monitor.is_empty(),
                        (trigger, index),
                        cx,
                        |action| {
                            action.fields.insert("monitor".into(), json!(""));
                            true
                        },
                    ))
                    .child(self.chip(
                        id("mb-all"),
                        "All monitors",
                        chosen_monitor.eq_ignore_ascii_case("all"),
                        (trigger, index),
                        cx,
                        |action| {
                            action.fields.insert("monitor".into(), json!("all"));
                            true
                        },
                    ))
                    .children(monitors.iter().map(|monitor| {
                        let mon_id = monitor.id.clone();
                        let on = chosen_monitor == mon_id;
                        self.chip(
                            id(&format!("mb-{mon_id}")),
                            monitor.name.clone(),
                            on,
                            (trigger, index),
                            cx,
                            move |action| {
                                action
                                    .fields
                                    .insert("monitor".into(), json!(mon_id.clone()));
                                true
                            },
                        )
                        .into_any_element()
                    }));

                let feature = MonitorFeature::parse(action.str_field("feature"));
                let entity_feat = cx.entity();
                let feature_seg = segmented_control(
                    id("mb-feature"),
                    vec![
                        (
                            "Brightness".to_string(),
                            feature == MonitorFeature::Brightness,
                            None,
                        ),
                        (
                            "Contrast".to_string(),
                            feature == MonitorFeature::Contrast,
                            None,
                        ),
                    ],
                    false,
                    &p,
                    move |idx, _, cx| {
                        let feat = if idx == 1 { "contrast" } else { "brightness" };
                        entity_feat.update(cx, |app, cx| {
                            app.edit_action(trigger, index, |action| {
                                action.fields.insert("feature".into(), json!(feat));
                                true
                            });
                            cx.notify();
                        });
                    },
                );

                let mode = action.str_field("mode").to_string();
                let entity_mode = cx.entity();
                let mode_seg = segmented_control(
                    id("mb-mode"),
                    vec![
                        ("Step (+/-)".to_string(), mode == "step", None),
                        ("Set exact".to_string(), mode == "set", None),
                        ("Toggle".to_string(), mode == "cycle", None),
                    ],
                    true,
                    &p,
                    move |idx, _, cx| {
                        let next_mode = match idx {
                            0 => "step",
                            1 => "set",
                            _ => "cycle",
                        };
                        entity_mode.update(cx, |app, cx| {
                            app.edit_action(trigger, index, |action| {
                                action.fields.insert("mode".into(), json!(next_mode));
                                match next_mode {
                                    "step" if action.fields.get("delta").is_none() => {
                                        action.fields.insert("delta".into(), json!(10));
                                    }
                                    "set" if action.fields.get("value").is_none() => {
                                        action.fields.insert("value".into(), json!(80));
                                    }
                                    "cycle" if action.fields.get("presets").is_none() => {
                                        action.fields.insert("presets".into(), json!([20, 80]));
                                    }
                                    _ => {}
                                }
                                true
                            });
                            cx.notify();
                        });
                    },
                );

                let loading = self.snapshot.monitors_loading;
                let refresh = Button::new(id("refresh-monitors-b"))
                    .ghost()
                    .xsmall()
                    .icon(AssetIcon::RefreshCw)
                    .disabled(loading)
                    .tooltip("Works on external monitors with DDC/CI enabled (not built-in laptop screens).")
                    .label(if loading {
                        "Scanning monitors…"
                    } else {
                        "Refresh monitors"
                    })
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.send(Command::RefreshMonitors);
                        cx.notify();
                    }));

                let mut form = v_flex()
                    .gap_2p5()
                    .child(self.inline_row("Control", feature_seg, cx))
                    .child(self.field_row("Mode", mode_seg, cx));

                let mut custom_row: Option<AnyElement> = None;
                match mode.as_str() {
                    "step" => {
                        let cur_delta = action
                            .fields
                            .get("delta")
                            .and_then(Value::as_i64)
                            .unwrap_or(0);
                        let quick = h_flex().w_full().gap_1().children(
                            [-20i64, -10, -5, 5, 10, 20].into_iter().map(|d| {
                                let label = if d > 0 {
                                    format!("+{d}%")
                                } else {
                                    format!("{d}%")
                                };
                                self.chip_flex(
                                    id(&format!("step-{d}")),
                                    label,
                                    cur_delta == d,
                                    (trigger, index),
                                    cx,
                                    move |action| {
                                        action.fields.insert("delta".into(), json!(d));
                                        true
                                    },
                                )
                            }),
                        );
                        let delta_str = if cur_delta == 0 {
                            String::new()
                        } else {
                            cur_delta.to_string()
                        };
                        let custom = self.custom_text_input(
                            format!("{}:{index}:mb-delta", trigger.as_str()),
                            &delta_str,
                            "e.g. 10 or -15",
                            window,
                            cx,
                            move |app, text| {
                                if let Ok(v) =
                                    text.trim().trim_end_matches('%').trim().parse::<i64>()
                                    && v != 0
                                    && (-100..=100).contains(&v)
                                {
                                    app.edit_action(trigger, index, |action| {
                                        action.fields.insert("delta".into(), json!(v));
                                        true
                                    });
                                }
                            },
                        );
                        form = form.child(self.field_row("Step size", quick, cx));
                        custom_row = Some(self.field_row("Custom step (-100 to 100)", custom, cx));
                    }
                    "set" => {
                        let cur_val = action.fields.get("value").and_then(Value::as_i64);
                        let quick = h_flex().w_full().gap_1().children(
                            [0i64, 25, 50, 75, 100].into_iter().map(|v| {
                                self.chip_flex(
                                    id(&format!("set-{v}")),
                                    format!("{v}%"),
                                    cur_val == Some(v),
                                    (trigger, index),
                                    cx,
                                    move |action| {
                                        action.fields.insert("value".into(), json!(v));
                                        true
                                    },
                                )
                            }),
                        );
                        let val_str = cur_val.map(|v| v.to_string()).unwrap_or_default();
                        let custom = self.custom_text_input(
                            format!("{}:{index}:mb-val", trigger.as_str()),
                            &val_str,
                            "0 to 100",
                            window,
                            cx,
                            move |app, text| {
                                if let Ok(v) =
                                    text.trim().trim_end_matches('%').trim().parse::<i64>()
                                    && (0..=100).contains(&v)
                                {
                                    app.edit_action(trigger, index, |action| {
                                        action.fields.insert("value".into(), json!(v));
                                        true
                                    });
                                }
                            },
                        );
                        form = form.child(self.field_row("Level", quick, cx));
                        custom_row = Some(self.field_row("Custom level (0 to 100)", custom, cx));
                    }
                    "cycle" => {
                        let presets = parse_percent_presets(action.fields.get("presets"));
                        let quick = h_flex()
                            .gap_1()
                            .flex_wrap()
                            .child(self.chip(
                                id("cyc-20-80"),
                                "20% ↔ 80%",
                                presets == [20, 80],
                                (trigger, index),
                                cx,
                                |action| {
                                    action.fields.insert("presets".into(), json!([20, 80]));
                                    true
                                },
                            ))
                            .child(self.chip(
                                id("cyc-15-50-90"),
                                "15% ↔ 50% ↔ 90%",
                                presets == [15, 50, 90],
                                (trigger, index),
                                cx,
                                |action| {
                                    action.fields.insert("presets".into(), json!([15, 50, 90]));
                                    true
                                },
                            ))
                            .child(self.chip(
                                id("cyc-10-60"),
                                "10% ↔ 60%",
                                presets == [10, 60],
                                (trigger, index),
                                cx,
                                |action| {
                                    action.fields.insert("presets".into(), json!([10, 60]));
                                    true
                                },
                            ));
                        let list_str = presets
                            .iter()
                            .map(u8::to_string)
                            .collect::<Vec<_>>()
                            .join(", ");
                        let custom = self.custom_text_input(
                            format!("{}:{index}:mb-presets", trigger.as_str()),
                            &list_str,
                            "e.g. 20, 80 or 15, 50, 90",
                            window,
                            cx,
                            move |app, text| {
                                let vals: Vec<u8> = text
                                    .split(',')
                                    .filter_map(|part| {
                                        part.trim()
                                            .trim_end_matches('%')
                                            .trim()
                                            .parse::<i64>()
                                            .ok()
                                            .map(|n| n.clamp(0, 100) as u8)
                                    })
                                    .collect();
                                if vals.len() >= 2 {
                                    app.edit_action(trigger, index, |action| {
                                        action.fields.insert("presets".into(), json!(vals));
                                        true
                                    });
                                }
                            },
                        );
                        form = form.child(self.field_row("Presets", quick, cx));
                        custom_row =
                            Some(self.field_row("Custom levels (comma-separated)", custom, cx));
                    }
                    _ => {}
                }

                form.child(h_flex().child(self.advanced_toggle(id("advanced"), cx)))
                    .when(self.advanced, |form| {
                        let form = form.child(self.field_row("Monitor", monitor_chips, cx));
                        let form = match custom_row {
                            Some(row) => form.child(row),
                            None => form,
                        };
                        form.child(h_flex().child(refresh))
                    })
                    .into_any_element()
            }
            "bash_script" => {
                let input = self.text_field(
                    (trigger, index),
                    "script",
                    action.str_field("script"),
                    FieldKind::Text,
                    window,
                    cx,
                );
                self.field_row("Command (runs in the background)", input, cx)
                    .into_any_element()
            }
            "delay" => {
                let seconds = action
                    .f64_field("seconds")
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                let input = self.text_field(
                    (trigger, index),
                    "seconds",
                    &seconds,
                    FieldKind::Number,
                    window,
                    cx,
                );
                v_flex()
                    .gap_1()
                    .child(self.field_row("Seconds", input, cx))
                    .child(note(&p, "0 to 600; the rest of the list waits."))
                    .into_any_element()
            }
            "host_switch" => {
                let target = action.fields.get("host").cloned().unwrap_or(json!("next"));
                let is_next = target
                    .as_str()
                    .is_some_and(|t| t.eq_ignore_ascii_case("next"));
                let slot = target.as_i64();
                let entity = cx.entity();
                segmented_control(
                    id("host-target"),
                    vec![
                        ("Next host".to_string(), is_next, None),
                        ("Host 1".to_string(), slot == Some(0), None),
                        ("Host 2".to_string(), slot == Some(1), None),
                    ],
                    true,
                    &p,
                    move |idx, _, cx| {
                        let val = match idx {
                            0 => json!("next"),
                            1 => json!(0),
                            _ => json!(1),
                        };
                        entity.update(cx, |app, cx| {
                            app.edit_action(trigger, index, |action| {
                                action.fields.insert("host".into(), val.clone());
                                true
                            });
                            cx.notify();
                        });
                    },
                )
            }
            "mode_toggle" => note(
                &p,
                "The pad's firmware owns the layer; this key only mirrors it.",
            )
            .into_any_element(),
            "home_assistant" => self.home_assistant_form(trigger, index, action, window, cx),
            "ha_webhook" => {
                let url = self.text_field(
                    (trigger, index),
                    "url",
                    action.str_field("url"),
                    FieldKind::Text,
                    window,
                    cx,
                );
                v_flex()
                    .gap_2()
                    .child(self.field_row("Webhook URL", url, cx))
                    .child(note(&p, "POSTs an empty JSON body to this URL."))
                    .into_any_element()
            }
            "http_request" => {
                use octopad_core::actions::url::validate_http_url;
                let method = match action.str_field("method").trim() {
                    "" => "POST".to_string(),
                    m => m.to_ascii_uppercase(),
                };
                const HTTP_METHODS: [&str; 5] = ["POST", "GET", "PUT", "PATCH", "DELETE"];
                let entity_m = cx.entity();
                let method_seg = segmented_control(
                    id("http-method"),
                    HTTP_METHODS
                        .iter()
                        .map(|m| ((*m).to_string(), method == *m, None))
                        .collect(),
                    true,
                    &p,
                    move |idx, _, cx| {
                        let m = HTTP_METHODS[idx];
                        entity_m.update(cx, |app, cx| {
                            app.edit_action(trigger, index, |action| {
                                action.fields.insert("method".into(), json!(m));
                                true
                            });
                            cx.notify();
                        });
                    },
                );
                let url_raw = action.str_field("url");
                let url_err = if url_raw.trim().is_empty() {
                    None
                } else {
                    validate_http_url(url_raw).err()
                };
                let url_input = self.custom_text_input(
                    format!("{}:{index}:http-url", trigger.as_str()),
                    url_raw,
                    "https://discord.com/api/webhooks/... or http://192.168.x.x/...",
                    window,
                    cx,
                    move |app, text| {
                        app.edit_action(trigger, index, |action| {
                            action.fields.insert("url".into(), json!(text));
                            true
                        });
                    },
                );
                let sends_body = matches!(method.as_str(), "POST" | "PUT" | "PATCH");
                let body_format = if action.str_field("bodyFormat").eq_ignore_ascii_case("text") {
                    "text"
                } else {
                    "json"
                };
                let body_raw = action.str_field("body");
                let json_err = if sends_body && body_format == "json" && !body_raw.trim().is_empty()
                {
                    serde_json::from_str::<Value>(body_raw)
                        .err()
                        .map(|e| format!("Invalid JSON: {e}"))
                } else {
                    None
                };

                let mut form = v_flex()
                    .gap_2p5()
                    .child(self.field_row("Method", method_seg, cx))
                    .child(self.field_row("URL", url_input, cx));
                if let Some(err) = url_err {
                    form = form.child(div().text_xs().text_color(p.color(p.warn)).child(err));
                }
                if sends_body {
                    let entity_fmt = cx.entity();
                    let fmt_seg = segmented_control(
                        id("http-fmt"),
                        vec![
                            ("JSON".to_string(), body_format == "json", None),
                            ("Plain text".to_string(), body_format == "text", None),
                        ],
                        false,
                        &p,
                        move |idx, _, cx| {
                            let fmt = if idx == 1 { "text" } else { "json" };
                            entity_fmt.update(cx, |app, cx| {
                                app.edit_action(trigger, index, |action| {
                                    action.fields.insert("bodyFormat".into(), json!(fmt));
                                    true
                                });
                                cx.notify();
                            });
                        },
                    );
                    let body_input = self.custom_textarea(
                        (trigger, index),
                        "body",
                        r#"{"content": "Hello from OctoPad"}"#,
                        body_raw,
                        window,
                        cx,
                    );
                    form = form
                        .child(self.inline_row("Body format", fmt_seg, cx))
                        .child(self.field_row("Body (optional)", body_input, cx));
                    if let Some(err) = json_err {
                        form = form.child(div().text_xs().text_color(p.color(p.warn)).child(err));
                    }
                }

                // Advanced: Custom headers + Timeout
                let headers = action.array_field("headers");
                let mut header_rows = v_flex().gap_1();
                for (hi, item) in headers.iter().enumerate() {
                    let k_val = item.get("key").and_then(Value::as_str).unwrap_or_default();
                    let v_val = item
                        .get("value")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let key_input = self.custom_text_input(
                        format!("{}:{index}:hdr-k-{hi}", trigger.as_str()),
                        k_val,
                        "Header (e.g. Authorization)",
                        window,
                        cx,
                        move |app, text| {
                            app.edit_action(trigger, index, |action| {
                                let mut list = action.array_field("headers");
                                if let Some(obj) = list.get_mut(hi).and_then(Value::as_object_mut) {
                                    obj.insert("key".into(), json!(text));
                                    action.fields.insert("headers".into(), Value::Array(list));
                                    return true;
                                }
                                false
                            });
                        },
                    );
                    let val_input = self.custom_text_input(
                        format!("{}:{index}:hdr-v-{hi}", trigger.as_str()),
                        v_val,
                        "Value",
                        window,
                        cx,
                        move |app, text| {
                            app.edit_action(trigger, index, |action| {
                                let mut list = action.array_field("headers");
                                if let Some(obj) = list.get_mut(hi).and_then(Value::as_object_mut) {
                                    obj.insert("value".into(), json!(text));
                                    action.fields.insert("headers".into(), Value::Array(list));
                                    return true;
                                }
                                false
                            });
                        },
                    );
                    let remove_btn = Button::new(id(&format!("hdr-rm-{hi}")))
                        .ghost()
                        .xsmall()
                        .label("×")
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.edit_action(trigger, index, |action| {
                                let mut list = action.array_field("headers");
                                if hi < list.len() {
                                    list.remove(hi);
                                    action.fields.insert("headers".into(), Value::Array(list));
                                    return true;
                                }
                                false
                            });
                            app.clear_form_fields();
                            cx.notify();
                        }));
                    header_rows = header_rows.child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(div().flex_1().child(key_input))
                            .child(div().flex_1().child(val_input))
                            .child(remove_btn),
                    );
                }
                let add_hdr = Button::new(id("hdr-add"))
                    .outline()
                    .xsmall()
                    .label("+ Add header")
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.edit_action(trigger, index, |action| {
                            let mut list = action.array_field("headers");
                            list.push(json!({"key": "", "value": ""}));
                            action.fields.insert("headers".into(), Value::Array(list));
                            true
                        });
                        cx.notify();
                    }));
                let timeout_str = action
                    .fields
                    .get("timeoutSecs")
                    .and_then(Value::as_u64)
                    .unwrap_or(10)
                    .to_string();
                let timeout_input = self.custom_text_input(
                    format!("{}:{index}:http-timeout", trigger.as_str()),
                    &timeout_str,
                    "1 to 60",
                    window,
                    cx,
                    move |app, text| {
                        if let Ok(secs) = text.trim().parse::<u64>()
                            && (1..=60).contains(&secs)
                        {
                            app.edit_action(trigger, index, |action| {
                                action.fields.insert("timeoutSecs".into(), json!(secs));
                                true
                            });
                        }
                    },
                );

                form.child(h_flex().child(self.advanced_toggle(id("advanced"), cx)))
                    .when(self.advanced, |form| {
                        form.child(
                            self.field_row(
                                "Custom headers (values hidden from logs)",
                                v_flex()
                                    .gap_1()
                                    .child(header_rows)
                                    .child(h_flex().child(add_hdr)),
                                cx,
                            ),
                        )
                        .child(self.field_row(
                            "Timeout (seconds, 1 to 60)",
                            timeout_input,
                            cx,
                        ))
                    })
                    .into_any_element()
            }
            _ => div().when(false, |d| d).into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entity(id: &str, name: &str) -> HaEntity {
        HaEntity {
            entity_id: id.into(),
            domain: id.split('.').next().unwrap().into(),
            friendly_name: name.into(),
            state: None,
            icon: None,
            services: vec!["toggle".into(), "turn_on".into()],
            default_service: "toggle".into(),
            detail: None,
        }
    }

    #[::core::prelude::v1::test]
    fn a_recorded_press_becomes_modifiers_and_a_key() {
        let press = |key: &str, modifiers: Modifiers| {
            record(&Keystroke {
                modifiers,
                key: key.into(),
                key_char: None,
            })
        };
        let shortcut = |modifiers: &[&'static str], key: &str| Recorded::Shortcut {
            modifiers: modifiers.to_vec(),
            key: key.into(),
        };
        let none = Modifiers::default();
        let ctrl = Modifiers {
            control: true,
            ..none
        };
        let all = Modifiers {
            control: true,
            alt: true,
            shift: true,
            platform: true,
            ..none
        };
        assert_eq!(press("s", ctrl), shortcut(&["ctrl"], "S"));
        assert_eq!(
            press("pageup", all),
            shortcut(&["ctrl", "alt", "shift", "super"], "PAGE_UP")
        );
        assert_eq!(press("!", ctrl), shortcut(&["ctrl", "shift"], "1"));
        assert_eq!(press("escape", none), Recorded::Cancel);
        assert_eq!(press("escape", ctrl), shortcut(&["ctrl"], "ESC"));
        assert_eq!(press("insert", none), Recorded::Unsupported);
    }

    #[::core::prelude::v1::test]
    fn the_entity_picker_filters_by_word_in_name_or_id_and_by_domain() {
        let list = [
            entity("light.kitchen", "Kitchen Ceiling"),
            entity("light.attic", "Attic"),
            entity("switch.kitchen_fan", "Extractor"),
        ];
        let ids = |query: &str, domain: Option<&str>| -> Vec<String> {
            filter_entities(&list, query, domain)
                .into_iter()
                .map(|e| e.entity_id.clone())
                .collect()
        };
        assert_eq!(ids("", None).len(), 3);
        assert_eq!(
            ids("KITCHEN", None),
            ["light.kitchen", "switch.kitchen_fan"]
        );
        assert_eq!(ids("kitchen ceil", None), ["light.kitchen"]);
        assert_eq!(ids("fan", Some("switch")), ["switch.kitchen_fan"]);
        assert!(ids("kitchen", Some("cover")).is_empty());
    }

    #[::core::prelude::v1::test]
    fn services_come_from_the_entity_then_the_domain() {
        let list = [entity("light.a", "A")];
        assert_eq!(services_for(&list, "light.a", ""), ["toggle", "turn_on"]);
        assert_eq!(services_for(&list, "", "light"), ["toggle", "turn_on"]);
        assert!(services_for(&list, "", "").is_empty());
    }

    // `use super::*` brings in gpui's own `test` attribute; ask for std's.
    #[::core::prelude::v1::test]
    fn the_picker_filters_by_every_word_ignoring_case() {
        let apps: Vec<AppEntry> = [
            "Visual Studio Code",
            "Notepad",
            "Notepad++",
            "7-Zip File Manager",
        ]
        .iter()
        .map(|name| AppEntry {
            name: (*name).into(),
            id: format!("C:\\{name}.lnk"),
        })
        .collect();
        let names = |query: &str| -> Vec<&str> {
            filter_apps(&apps, query)
                .iter()
                .map(|a| a.name.as_str())
                .collect()
        };
        assert_eq!(names("").len(), 4, "no query lists everything");
        assert_eq!(names("note"), ["Notepad", "Notepad++"]);
        assert_eq!(names("STUDIO code"), ["Visual Studio Code"]);
        assert_eq!(names("zip manager"), ["7-Zip File Manager"]);
        assert!(names("nothing like this").is_empty());
    }

    #[::core::prelude::v1::test]
    fn text_fields_store_the_text_and_number_fields_store_a_number() {
        let mut action = Action::new("delay");
        assert!(set_field(
            &mut action,
            "seconds",
            " 1.5 ",
            FieldKind::Number
        ));
        assert_eq!(action.f64_field("seconds"), Some(1.5));
        assert!(!set_field(
            &mut action,
            "seconds",
            "soon",
            FieldKind::Number
        ));
        assert!(!set_field(&mut action, "seconds", "NaN", FieldKind::Number));
        assert!(!set_field(&mut action, "seconds", "", FieldKind::Number));
        assert_eq!(
            action.f64_field("seconds"),
            Some(1.5),
            "a bad edit changes nothing"
        );

        let mut text = Action::new("text");
        assert!(set_field(&mut text, "text", "héllo wörld", FieldKind::Text));
        assert_eq!(text.str_field("text"), "héllo wörld");
    }
}
