//! Public halves of the manifest signing keys (key id to DER
//! `SubjectPublicKeyInfo`). Ship the next key here one release before signing
//! with it. Same key as `octopad_update/keys.py`: a new one would orphan every
//! installed copy.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

const APP_2026: &str = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEUIwxuSiKMtpYrKiqCT1DhnhtwVvObvzUV0lIkHwwAzmxG/+2U+9xydLZ9pISNkVT1Y7rUqYpTTIH9giEUpU8tg==";

/// `(key id, DER bytes)` pairs the app trusts.
pub fn app_public_keys() -> Vec<(String, Vec<u8>)> {
    vec![("app-2026".into(), decode(APP_2026))]
}

fn decode(text: &str) -> Vec<u8> {
    STANDARD.decode(text).expect("embedded key is valid base64")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_key_is_a_p256_spki() {
        let keys = app_public_keys();
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].0, "app-2026");
        assert_eq!(keys[0].1.len(), 91);
        assert!(
            keys[0]
                .1
                .starts_with(&super::super::manifest::P256_SPKI_PREFIX)
        );
    }
}
