//! The payload form of each action kind, shown under the kind picker.
//!
//! Forms render `snapshot.active_button` and answer every edit with a single
//! `SetAction` that replaces the whole action. The only state kept here is
//! widget state: one text input per (trigger, row, field).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::*;
use octopad_core::config::{MEDIA_KEYS, SYSTEM_ACTION_PRESETS};
use octopad_core::snapshot::{AppEntry, HaEntity};
use octopad_core::{Action, Command, Trigger};
use serde_json::{Value, json};

use crate::app::{OctoPadApp, WhenExt};
use crate::theme::Palette;

const MODIFIERS: [(&str, &str); 4] = [
    ("ctrl", "Ctrl"),
    ("alt", "Alt"),
    ("shift", "Shift"),
    ("super", "Win"),
];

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

    fn chip(
        &self,
        id: String,
        label: impl Into<SharedString>,
        active: bool,
        at: (Trigger, usize),
        cx: &mut Context<Self>,
        edit: impl Fn(&mut Action) -> bool + 'static,
    ) -> AnyElement {
        let (trigger, index) = at;
        let chip =
            Button::new(id)
                .xsmall()
                .label(label)
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.edit_action(trigger, index, &edit);
                    cx.notify();
                }));
        if active {
            chip.primary().into_any_element()
        } else {
            chip.outline().into_any_element()
        }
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
            let chip = Button::new(id(&format!("domain-{}", name.unwrap_or("all"))))
                .xsmall()
                .label(name.unwrap_or("All").to_string())
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.ha_domain = owned.clone();
                    cx.notify();
                }));
            if on {
                chip.primary().into_any_element()
            } else {
                chip.outline().into_any_element()
            }
        };
        let chips = h_flex()
            .gap_1()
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
            .link()
            .xsmall()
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
                        action.fields.insert("service".into(), json!(name));
                        true
                    },
                )
            }));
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
        v_flex()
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
            .child(self.field_row("Entity id (manual)", entity_field, cx))
            .child(self.field_row("Service (manual)", service_field, cx))
            .into_any_element()
    }

    fn field_row(
        &self,
        label: &'static str,
        field: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette(cx);
        v_flex()
            .gap_1()
            .child(div().text_xs().text_color(p.muted()).child(label))
            .child(field)
            .into_any_element()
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
                    .child(self.field_row("Modifiers", chips, cx))
                    .child(self.field_row("Key", key, cx))
                    .child(note(&p, "A-Z, 0-9, F1-F24, ENTER, ESC, TAB, SPACE, BACKSPACE, DELETE, arrows, HOME, END, PAGE_UP, PAGE_DOWN"))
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
                        self.field_row(category, chips, cx).into_any_element()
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
                    .link()
                    .xsmall()
                    .label("Rescan Start Menu")
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.send(Command::RescanApps);
                        cx.notify();
                    }));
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
                    .child(self.field_row("Shortcut or program path", path, cx))
                    .child(self.field_row("Name shown on the key", name, cx))
                    .into_any_element()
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
                    .link()
                    .xsmall()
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
                h_flex()
                    .gap_1()
                    .child(self.chip(
                        id("next"),
                        "Next host",
                        is_next,
                        (trigger, index),
                        cx,
                        |action| {
                            action.fields.insert("host".into(), json!("next"));
                            true
                        },
                    ))
                    .children((0..2).map(|n| {
                        self.chip(
                            id(&format!("h{n}")),
                            format!("Host {}", n + 1),
                            slot == Some(n),
                            (trigger, index),
                            cx,
                            move |action| {
                                action.fields.insert("host".into(), json!(n));
                                true
                            },
                        )
                        .into_any_element()
                    }))
                    .into_any_element()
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
                    .child(note(
                        &p,
                        "POSTs an empty JSON body to this URL. The URL is the secret: no token is sent.",
                    ))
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
        }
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
