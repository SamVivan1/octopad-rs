//! Core tests: Home Assistant commands.

use super::common::*;
use crate::command::Command;
use crate::config::Action;
use crate::core::*;
use crate::event::Level;
use crate::ha::config::MemoryStore;
use crate::ha::http::fake::FakeHttp;
use crate::ha::runtime::HaRuntime;

fn with_fake(state: &mut AppState, http: &Arc<FakeHttp>) {
    state.ha_rt = HaRuntime::new(
        state.paths.clone(),
        http.clone(),
        true,
        Arc::new(MemoryStore::default()),
    );
}

#[test]
fn saved_credentials_show_in_the_snapshot_but_never_the_token() {
    let mut state = state();
    let http = Arc::new(FakeHttp::default());
    http.route("/api/", 200, "{}")
        .route("/api/states", 200, "[]");
    with_fake(&mut state, &http);
    let events = state.apply(Command::SetHaCredentials {
        url: "http://ha:8123/".into(),
        token: "very-secret-token".into(),
    });
    assert_eq!(
        events,
        [Event::toast(Level::Info, "Home Assistant settings saved")]
    );
    let snapshot = state.snapshot();
    assert!(snapshot.ha.configured);
    assert_eq!(snapshot.ha.url.as_deref(), Some("http://ha:8123"));
    let json = serde_json::to_string(&snapshot).unwrap();
    assert!(
        !json.contains("very-secret-token"),
        "the token is not in snapshots"
    );
    let saved = std::fs::read_to_string(state.paths.ha_config_file()).unwrap();
    assert!(
        !saved.contains("very-secret-token"),
        "the token is kept in the keyring, not ha_config.json"
    );
    assert_eq!(snapshot.ha.token_storage, "keyring");
    let config_json = std::fs::read_to_string(state.paths.config_file()).unwrap_or_default();
    assert!(!config_json.contains("very-secret-token"));
}

#[test]
fn testing_without_credentials_says_so() {
    let mut state = state();
    let events = state.apply(Command::TestHaConnection);
    assert_eq!(
        events,
        [Event::failed("Home Assistant URL or Token not configured")]
    );
    assert!(!state.snapshot().ha.configured);
}

#[test]
fn a_service_call_goes_through_the_action_runner() {
    let mut state = state();
    let jobs = jobs_channel(&mut state);
    let action = Action::new("home_assistant")
        .with("entityId", serde_json::json!("light.kitchen"))
        .with("service", serde_json::json!("toggle"));
    let events = state.apply(Command::CallHaService {
        action: action.clone(),
    });
    assert!(events.is_empty());
    state.flush_jobs();
    let job = jobs.try_recv().expect("the action was queued");
    assert_eq!(job.actions, vec![action]);
}

#[test]
fn reloading_entities_updates_the_snapshot() {
    let mut state = state();
    let http = Arc::new(FakeHttp::default());
    http.route("/api/", 200, "{}").route(
        "/api/states",
        200,
        r#"[{"entity_id":"light.a","state":"on","attributes":{"friendly_name":"A"}}]"#,
    );
    with_fake(&mut state, &http);
    state.apply(Command::SetHaCredentials {
        url: "http://ha:8123".into(),
        token: "t".into(),
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while state.snapshot().ha.entity_count == 0 && std::time::Instant::now() < deadline {
        state.poll_ha(std::time::Instant::now());
        std::thread::sleep(Duration::from_millis(2));
    }
    let ha = state.snapshot().ha;
    assert_eq!(ha.entity_count, 1);
    assert_eq!(ha.entities[0].entity_id, "light.a");
    assert!(ha.connected);
    assert_eq!(ha.entity_source, "live");
}
