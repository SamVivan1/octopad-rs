//! Public halves of the manifest signing keys (key id to DER
//! `SubjectPublicKeyInfo`). Ship the next key here one release before signing
//! with it. Same key as `octopad_update/keys.py`: a new one would orphan every
//! installed copy.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

const APP_2026: &str = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEUIwxuSiKMtpYrKiqCT1DhnhtwVvObvzUV0lIkHwwAzmxG/+2U+9xydLZ9pISNkVT1Y7rUqYpTTIH9giEUpU8tg==";

/// Signs the Rust app's own feed (`feed::RUST_FEED_URL`). A separate key from
/// `app-2026`, whose private half belongs to the Python release job.
const RUST_APP_2026: &str = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEeWmjG/HnRn9FuzmE/Vp+xpaAVxaCeJ1RJZF3v0BAFIyt9UgX0qlA4bCaFArdoUyCRnZ9Wo8pZkRI1P6vca5r0g==";

/// Signs `firmware.json` in the `octopad-firmware` repository. The key before
/// it (`fw-2026`) was lost, so every pad was flashed once over USB with this
/// one embedded.
const FIRMWARE_2027: &str = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEnuVOBdtmArZjpubxT0qnhdwIQqFxt4+ITJtSiXdZiJCOxbYakMm8/wPQ9DJchabUwJlwGpsvwHsSa3YsaFLoZg==";

/// The key the firmware feed is signed with.
pub fn firmware_public_keys() -> Vec<(String, Vec<u8>)> {
    vec![("fw-2027".into(), decode(FIRMWARE_2027))]
}

/// `(key id, DER bytes)` pairs the app trusts.
pub fn app_public_keys() -> Vec<(String, Vec<u8>)> {
    vec![("app-2026".into(), decode(APP_2026))]
}

/// The key the Rust app's own feed is signed with.
pub fn rust_app_public_keys() -> Vec<(String, Vec<u8>)> {
    vec![("rust-app-2026".into(), decode(RUST_APP_2026))]
}

fn decode(text: &str) -> Vec<u8> {
    STANDARD.decode(text).expect("embedded key is valid base64")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_released_firmware_feed_verifies_with_the_embedded_key() {
        let manifest = super::super::manifest::parse_firmware(
            include_bytes!("testdata/firmware.json"),
            include_bytes!("testdata/firmware.json.sig"),
            &firmware_public_keys(),
        )
        .unwrap();
        assert_eq!(manifest.key_id, "fw-2027");
        let firmware = manifest.firmware.unwrap();
        assert_eq!(firmware.version, "2.9.3");
        assert_eq!(firmware.key_id, "fw-2027");
        assert!(firmware.asset.url.contains("/octopad-firmware/releases/"));
        // Neither app key may vouch for firmware.
        assert!(
            super::super::manifest::parse_firmware(
                include_bytes!("testdata/firmware.json"),
                include_bytes!("testdata/firmware.json.sig"),
                &rust_app_public_keys(),
            )
            .is_err()
        );
    }

    #[test]
    fn the_rust_feed_key_is_another_p256_spki() {
        let rust = rust_app_public_keys();
        assert_eq!(rust[0].0, "rust-app-2026");
        assert_eq!(rust[0].1.len(), 91);
        assert!(
            rust[0]
                .1
                .starts_with(&super::super::manifest::P256_SPKI_PREFIX)
        );
        assert_ne!(rust[0].1, app_public_keys()[0].1);
    }

    /// Made by `packaging/release/release_manifest.py` with the real private
    /// key: proves the release script and this parser agree on the signature
    /// and the document shape.
    #[test]
    fn a_manifest_from_the_release_script_verifies() {
        let manifest = super::super::manifest::parse(
            include_bytes!("testdata/latest.json"),
            include_bytes!("testdata/latest.json.sig"),
            &rust_app_public_keys(),
        )
        .expect("signed by rust-app-2026");
        assert_eq!(manifest.key_id, "rust-app-2026");
        assert!(manifest.app.contains_key("rust-windows"));
        assert!(manifest.firmware.is_none());
        assert!(
            super::super::manifest::parse(
                include_bytes!("testdata/latest.json"),
                include_bytes!("testdata/latest.json.sig"),
                &app_public_keys(),
            )
            .is_err()
        );
    }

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
