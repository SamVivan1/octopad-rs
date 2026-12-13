//! Operating-system implementations of [`crate::actions::SystemActions`].

pub mod keys;

#[cfg(windows)]
pub mod win;

/// New speaker volume after `delta`, clamped to 0..=1.
pub fn volume_target(current: f32, delta: f32) -> f32 {
    (current + delta).clamp(0.0, 1.0)
}

pub fn volume_message(level: f32) -> String {
    format!("Volume {}%", (level * 100.0).round() as i32)
}

pub fn mute_message(was_muted: bool, what: &str) -> String {
    format!("{what} {}", if was_muted { "unmuted" } else { "muted" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_clamps_and_reports_whole_percent() {
        assert_eq!(volume_target(0.98, 0.05), 1.0);
        assert_eq!(volume_target(0.02, -0.05), 0.0);
        assert!((volume_target(0.5, 0.05) - 0.55).abs() < 1e-6);
        assert_eq!(volume_message(0.55), "Volume 55%");
        assert_eq!(volume_message(1.0), "Volume 100%");
    }

    #[test]
    fn mute_messages_name_the_new_state() {
        assert_eq!(mute_message(false, "Speaker"), "Speaker muted");
        assert_eq!(mute_message(true, "Speaker"), "Speaker unmuted");
    }
}
