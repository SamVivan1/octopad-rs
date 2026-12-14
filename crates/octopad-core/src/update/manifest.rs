//! Verify and parse `latest.json`. Nothing is read from the document until its
//! signature has verified.

use std::collections::BTreeMap;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ring::signature::{ECDSA_P256_SHA256_ASN1, UnparsedPublicKey};
use serde_json::Value;

use crate::semver;

/// Largest asset the updater will accept (`MAX_ASSET_SIZE` in Python).
pub const MAX_ASSET_SIZE: u64 = 256 * 1024 * 1024;

/// ASN.1 header of a P-256 `SubjectPublicKeyInfo`; the 65-byte point follows.
pub const P256_SPKI_PREFIX: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a,
    0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestError(pub String);

impl std::fmt::Display for ManifestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ManifestError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirmwareAsset {
    pub asset: Asset,
    pub version: String,
    pub min_app: String,
    pub key_id: String,
    pub signature: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub key_id: String,
    pub version: String,
    pub released: String,
    pub notes_url: String,
    /// Platform name (`windows`, `linux`, ...) to its installer.
    pub app: BTreeMap<String, Asset>,
    pub firmware: Option<FirmwareAsset>,
}

fn signed_by(data: &[u8], signature: &[u8], public_der: &[u8]) -> bool {
    let Some(point) = public_der.strip_prefix(&P256_SPKI_PREFIX) else {
        return false;
    };
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, point)
        .verify(data, signature)
        .is_ok()
}

fn invalid(field: &str) -> ManifestError {
    ManifestError(format!("manifest field is not valid: {field}"))
}

fn text<'a>(doc: &'a Value, field: &str) -> Result<&'a str, ManifestError> {
    doc.get(field)
        .and_then(Value::as_str)
        .ok_or_else(|| invalid(field))
}

fn url(doc: &Value, field: &str) -> Result<String, ManifestError> {
    let value = text(doc, field)?;
    if value.starts_with("https://") {
        Ok(value.to_string())
    } else {
        Err(invalid(field))
    }
}

fn version(doc: &Value, field: &str) -> Result<String, ManifestError> {
    let value = text(doc, field)?;
    semver::parse(value).map_err(|_| invalid(field))?;
    Ok(value.to_string())
}

fn asset(doc: &Value) -> Result<Asset, ManifestError> {
    if !doc.is_object() {
        return Err(invalid("asset"));
    }
    let digest = text(doc, "sha256")?;
    if digest.len() != 64
        || !digest
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(invalid("sha256"));
    }
    let size = match doc.get("size") {
        Some(Value::Number(n)) => n.as_u64().filter(|s| (1..=MAX_ASSET_SIZE).contains(s)),
        _ => None,
    }
    .ok_or_else(|| invalid("size"))?;
    Ok(Asset {
        url: url(doc, "url")?,
        sha256: digest.to_string(),
        size,
    })
}

fn firmware(doc: &Value) -> Result<FirmwareAsset, ManifestError> {
    let asset = asset(doc)?;
    let key_id = text(doc, "key_id")?;
    let key_ok = (1..=15).contains(&key_id.len())
        && key_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if !key_ok {
        return Err(invalid("key_id"));
    }
    let signature = STANDARD
        .decode(text(doc, "signature")?)
        .map_err(|_| invalid("signature"))?;
    Ok(FirmwareAsset {
        asset,
        version: version(doc, "version")?,
        min_app: version(doc, "min_app")?,
        key_id: key_id.to_string(),
        signature,
    })
}

/// Check `signature` over `data` against any of `keys`, then read the document.
pub fn parse(
    data: &[u8],
    signature: &[u8],
    keys: &[(String, Vec<u8>)],
) -> Result<Manifest, ManifestError> {
    parse_document(data, signature, keys, true)
}

/// The firmware repository's `firmware.json`: the same document without
/// installers, and with a firmware entry.
pub fn parse_firmware(
    data: &[u8],
    signature: &[u8],
    keys: &[(String, Vec<u8>)],
) -> Result<Manifest, ManifestError> {
    let manifest = parse_document(data, signature, keys, false)?;
    if manifest.firmware.is_none() {
        return Err(invalid("firmware"));
    }
    Ok(manifest)
}

fn parse_document(
    data: &[u8],
    signature: &[u8],
    keys: &[(String, Vec<u8>)],
    with_app: bool,
) -> Result<Manifest, ManifestError> {
    let signers: Vec<&str> = keys
        .iter()
        .filter(|(_, public)| signed_by(data, signature, public))
        .map(|(id, _)| id.as_str())
        .collect();
    if signers.is_empty() {
        return Err(ManifestError("manifest signature is not valid".into()));
    }
    let doc: Value = std::str::from_utf8(data)
        .ok()
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or_else(|| ManifestError("manifest is not valid JSON".into()))?;
    if !doc.is_object() {
        return Err(invalid("document"));
    }
    if doc.get("schema").and_then(Value::as_u64) != Some(1) {
        return Err(invalid("schema"));
    }
    if doc.get("channel").and_then(Value::as_str) != Some("stable") {
        return Err(invalid("channel"));
    }
    let key_id = match doc.get("key_id").and_then(Value::as_str) {
        Some(id) if signers.contains(&id) => id.to_string(),
        _ => return Err(invalid("key_id")),
    };
    let empty = serde_json::Map::new();
    let app = if with_app {
        doc.get("app")
            .and_then(Value::as_object)
            .ok_or_else(|| invalid("app"))?
    } else {
        &empty
    };
    let firmware_doc = doc.get("firmware").filter(|v| !v.is_null());
    Ok(Manifest {
        key_id,
        version: version(&doc, "version")?,
        released: text(&doc, "released")?.to_string(),
        notes_url: url(&doc, "notes_url")?,
        app: app
            .iter()
            .map(|(name, entry)| Ok((name.clone(), asset(entry)?)))
            .collect::<Result<_, ManifestError>>()?,
        firmware: firmware_doc.map(firmware).transpose()?,
    })
}

#[cfg(test)]
pub(crate) mod testing {
    //! Sign manifests in tests with a throw-away key.
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair};

    pub struct Signer {
        pair: EcdsaKeyPair,
        pub id: String,
    }

    impl Signer {
        pub fn new(id: &str) -> Self {
            let rng = SystemRandom::new();
            let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng)
                .expect("key generation");
            let pair =
                EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng)
                    .expect("key");
            Self {
                pair,
                id: id.into(),
            }
        }

        pub fn public(&self) -> (String, Vec<u8>) {
            let mut der = P256_SPKI_PREFIX.to_vec();
            der.extend_from_slice(self.pair.public_key().as_ref());
            (self.id.clone(), der)
        }

        pub fn sign(&self, data: &[u8]) -> Vec<u8> {
            self.pair
                .sign(&SystemRandom::new(), data)
                .expect("sign")
                .as_ref()
                .to_vec()
        }
    }

    pub const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    pub fn document(key_id: &str) -> serde_json::Value {
        serde_json::json!({
            "schema": 1,
            "channel": "stable",
            "key_id": key_id,
            "version": "1.2.0",
            "released": "2026-12-01",
            "notes_url": "https://example.test/notes",
            "app": {"windows": {"url": "https://example.test/OctoPad.exe", "sha256": DIGEST, "size": 1000}},
            "firmware": {
                "url": "https://example.test/fw.bin", "sha256": DIGEST, "size": 2000,
                "version": "0.9.0", "min_app": "1.0.0", "key_id": "fw-1",
                "signature": "AAEC"
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    fn signed(doc: &serde_json::Value) -> (Signer, Vec<u8>, Vec<u8>) {
        let signer = Signer::new("app-test");
        let data = serde_json::to_vec(doc).unwrap();
        let signature = signer.sign(&data);
        (signer, data, signature)
    }

    #[test]
    fn a_good_manifest_parses() {
        let (signer, data, sig) = signed(&document("app-test"));
        let manifest = parse(&data, &sig, &[signer.public()]).unwrap();
        assert_eq!(manifest.version, "1.2.0");
        assert_eq!(manifest.app["windows"].size, 1000);
        let firmware = manifest.firmware.unwrap();
        assert_eq!(firmware.version, "0.9.0");
        assert_eq!(firmware.signature, [0, 1, 2]);
    }

    #[test]
    fn the_firmware_feed_needs_a_firmware_entry_but_no_installers() {
        let mut doc = document("app-test");
        doc.as_object_mut().unwrap().remove("app");
        let (signer, data, sig) = signed(&doc);
        let manifest = parse_firmware(&data, &sig, &[signer.public()]).unwrap();
        assert!(manifest.app.is_empty());
        assert_eq!(manifest.firmware.unwrap().version, "0.9.0");
        // The app feed still insists on installers.
        assert!(parse(&data, &sig, &[signer.public()]).is_err());
        doc["firmware"] = serde_json::Value::Null;
        let (signer, data, sig) = signed(&doc);
        assert!(parse_firmware(&data, &sig, &[signer.public()]).is_err());
    }

    #[test]
    fn a_tampered_document_is_refused() {
        let (signer, mut data, sig) = signed(&document("app-test"));
        data[10] ^= 1;
        let error = parse(&data, &sig, &[signer.public()]).unwrap_err();
        assert_eq!(error.0, "manifest signature is not valid");
    }

    #[test]
    fn a_signature_from_another_key_is_refused() {
        let (_, data, sig) = signed(&document("app-test"));
        let other = Signer::new("app-test");
        assert!(parse(&data, &sig, &[other.public()]).is_err());
        assert!(parse(&data, &sig, &[]).is_err());
    }

    #[test]
    fn the_document_must_name_the_key_that_signed_it() {
        let (signer, data, sig) = signed(&document("someone-else"));
        let error = parse(&data, &sig, &[signer.public()]).unwrap_err();
        assert_eq!(error.0, "manifest field is not valid: key_id");
    }

    fn refused(edit: impl FnOnce(&mut serde_json::Value)) -> String {
        let mut doc = document("app-test");
        edit(&mut doc);
        let (signer, data, sig) = signed(&doc);
        parse(&data, &sig, &[signer.public()]).unwrap_err().0
    }

    #[test]
    fn every_field_is_checked() {
        use serde_json::json;
        let field = |name: &str| format!("manifest field is not valid: {name}");
        assert_eq!(refused(|d| d["schema"] = json!(2)), field("schema"));
        assert_eq!(refused(|d| d["channel"] = json!("beta")), field("channel"));
        assert_eq!(refused(|d| d["version"] = json!("nope")), field("version"));
        assert_eq!(
            refused(|d| d["notes_url"] = json!("http://example.test")),
            field("notes_url")
        );
        assert_eq!(
            refused(|d| d["app"]["windows"]["url"] = json!("http://example.test/a")),
            field("url")
        );
        assert_eq!(
            refused(|d| d["app"]["windows"]["sha256"] = json!("ABC")),
            field("sha256")
        );
        assert_eq!(
            refused(|d| d["app"]["windows"]["size"] = json!(0)),
            field("size")
        );
        assert_eq!(
            refused(|d| d["app"]["windows"]["size"] = json!(MAX_ASSET_SIZE + 1)),
            field("size")
        );
        assert_eq!(
            refused(|d| d["app"]["windows"]["size"] = json!(10.0)),
            field("size")
        );
        assert_eq!(
            refused(|d| d["firmware"]["key_id"] = json!("has space")),
            field("key_id")
        );
        assert_eq!(
            refused(|d| d["firmware"]["signature"] = json!("not base64!")),
            field("signature")
        );
        assert_eq!(
            refused(|d| d["firmware"]["min_app"] = json!("x")),
            field("min_app")
        );
    }

    #[test]
    fn firmware_is_optional() {
        let mut doc = document("app-test");
        doc.as_object_mut().unwrap().remove("firmware");
        let (signer, data, sig) = signed(&doc);
        assert!(
            parse(&data, &sig, &[signer.public()])
                .unwrap()
                .firmware
                .is_none()
        );
        doc["firmware"] = serde_json::Value::Null;
        let (signer, data, sig) = signed(&doc);
        assert!(
            parse(&data, &sig, &[signer.public()])
                .unwrap()
                .firmware
                .is_none()
        );
    }

    #[test]
    fn text_that_is_not_json_is_refused_after_the_signature_passes() {
        let signer = Signer::new("app-test");
        let data = b"not json".to_vec();
        let sig = signer.sign(&data);
        let error = parse(&data, &sig, &[signer.public()]).unwrap_err();
        assert_eq!(error.0, "manifest is not valid JSON");
    }
}
