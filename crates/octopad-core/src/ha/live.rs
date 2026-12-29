//! The real [`HomeAssistant`] the action runner uses.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use super::client;
use super::config::Credentials;
use super::http::Http;
use crate::actions::{ActionResult, HomeAssistant};

/// Credentials shared between the worker (which edits them) and the runner
/// thread (which reads them when a press calls a service).
pub type SharedCredentials = Arc<RwLock<Option<Credentials>>>;

pub struct LiveHomeAssistant {
    pub http: Arc<dyn Http>,
    pub credentials: SharedCredentials,
    pub refresh: Arc<AtomicBool>,
}

impl LiveHomeAssistant {
    fn current(&self) -> Option<Credentials> {
        self.credentials
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl HomeAssistant for LiveHomeAssistant {
    fn webhook(&mut self, url: &str, payload: &serde_json::Value) -> ActionResult {
        client::send_webhook(self.http.as_ref(), url, payload)
    }

    fn call_service(
        &mut self,
        domain: &str,
        service: &str,
        entity_id: &str,
        data: &serde_json::Value,
    ) -> ActionResult {
        let creds = self.current();
        let result = client::call_service(
            self.http.as_ref(),
            creds.as_ref(),
            domain,
            service,
            entity_id,
            data,
        );
        if result.ok {
            self.refresh.store(true, Ordering::Release);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Executor;
    use crate::config::Action;
    use crate::ha::http::fake::FakeHttp;

    struct NoSystem;
    impl crate::actions::SystemActions for NoSystem {
        fn shortcut(&mut self, _: &[String], _: &str) -> ActionResult {
            ActionResult::fail("-")
        }
        fn text(&mut self, _: &str) -> ActionResult {
            ActionResult::fail("-")
        }
        fn media(&mut self, _: &str) -> ActionResult {
            ActionResult::fail("-")
        }
        fn volume(&mut self, _: f32) -> ActionResult {
            ActionResult::fail("-")
        }
        fn toggle_mute(&mut self) -> ActionResult {
            ActionResult::fail("-")
        }
        fn toggle_mic(&mut self) -> ActionResult {
            ActionResult::fail("-")
        }
        fn lock_screen(&mut self) -> ActionResult {
            ActionResult::fail("-")
        }
        fn open_terminal(&mut self) -> ActionResult {
            ActionResult::fail("-")
        }
        fn screenshot(&mut self) -> ActionResult {
            ActionResult::fail("-")
        }
        fn launch(&mut self, _: &str, _: &str, _: bool) -> ActionResult {
            ActionResult::fail("-")
        }
        fn open_url(&mut self, _: &str) -> ActionResult {
            ActionResult::fail("-")
        }
        fn paste_text(&mut self, _: &str, _: bool, _: bool, _: bool) -> ActionResult {
            ActionResult::fail("-")
        }
        fn switch_output(&mut self, _: &str) -> ActionResult {
            ActionResult::fail("-")
        }
        fn outputs(&mut self) -> Vec<crate::actions::AudioOutput> {
            Vec::new()
        }
        fn monitors(&mut self) -> Vec<crate::actions::MonitorInfo> {
            Vec::new()
        }
        fn monitor_input(&mut self, _: Option<&str>) -> Option<u8> {
            None
        }
        fn set_monitor_input(&mut self, _: Option<&str>, _: u8) -> ActionResult {
            ActionResult::fail("-")
        }
        fn adjust_monitor_vcp(
            &mut self,
            _: Option<&str>,
            _: bool,
            _: crate::platform::monitor::MonitorFeature,
            _: &crate::platform::monitor::MonitorVcpMode,
        ) -> ActionResult {
            ActionResult::fail("-")
        }
        fn script(&mut self, _: &str) -> ActionResult {
            ActionResult::fail("-")
        }
    }
    struct NoPad;
    impl crate::actions::PadControl for NoPad {
        fn send_command(&mut self, _: &str) -> bool {
            false
        }
        fn switch_host(&mut self, _: u8) -> bool {
            false
        }
    }

    #[test]
    fn the_executor_reaches_home_assistant_with_real_messages() {
        let http = Arc::new(FakeHttp::default());
        http.reply(200, "[]").reply(200, "");
        let credentials: SharedCredentials =
            Arc::new(RwLock::new(Some(Credentials::new("http://ha:8123", "tok"))));
        let refresh = Arc::new(AtomicBool::new(false));
        let mut ha = LiveHomeAssistant {
            http: http.clone(),
            credentials: credentials.clone(),
            refresh: refresh.clone(),
        };
        let (mut system, mut pad) = (NoSystem, NoPad);
        let sleep = |_| {};
        let mut executor = Executor {
            system: &mut system,
            pad: &mut pad,
            home_assistant: &mut ha,
            http: http.as_ref(),
            sleep: &sleep,
        };
        let service = Action::new("home_assistant")
            .with("entityId", serde_json::json!("light.kitchen"))
            .with("service", serde_json::json!("turn_off"));
        let result = executor.execute(&service);
        assert_eq!(
            result,
            ActionResult::ok("Service light.turn_off executed successfully")
        );
        assert!(refresh.load(Ordering::Acquire));
        let hook = Action::new("ha_webhook")
            .with("url", serde_json::json!("http://ha:8123/api/webhook/x"));
        assert_eq!(
            executor.execute(&hook),
            ActionResult::ok("Webhook sent to Home Assistant (HTTP 200)")
        );
        assert_eq!(
            http.seen()[0].url,
            "http://ha:8123/api/services/light/turn_off",
            "domain inferred from the entity id"
        );
    }

    #[test]
    fn editing_the_shared_credentials_changes_what_the_runner_uses() {
        let http = Arc::new(FakeHttp::default());
        http.reply(200, "[]");
        let credentials: SharedCredentials = Arc::default();
        let mut ha = LiveHomeAssistant {
            http: http.clone(),
            credentials: credentials.clone(),
            refresh: Arc::default(),
        };
        let empty = serde_json::json!({});
        assert_eq!(
            ha.call_service("light", "toggle", "light.a", &empty),
            ActionResult::fail("Home Assistant not configured")
        );
        *credentials.write().unwrap() = Some(Credentials::new("http://ha:8123", "tok"));
        assert!(ha.call_service("light", "toggle", "light.a", &empty).ok);
    }
}
