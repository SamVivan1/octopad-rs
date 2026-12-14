# 0013 — `ring` and `base64` for the signed update feed

**Status:** accepted (M5-01)

## Context

The release feed (`latest.json` plus `latest.json.sig`) is signed with ECDSA
P-256 over SHA-256; the signature is ASN.1 DER and the public key is a DER
`SubjectPublicKeyInfo`, exactly what Python's `cryptography` package reads in
`octopad_update/manifest.py`. The Rust app must accept the same files with the
same embedded key. Downloaded assets are checked against a SHA-256 digest.

## Decision

- `ring` 0.17 verifies the signature (`ECDSA_P256_SHA256_ASN1`) and computes the
  SHA-256 of downloads. It is already in the dependency tree as the crypto
  provider of `rustls` (ADR 0012), so no new code is compiled. The SPKI wrapper
  is a fixed 26-byte prefix in front of the 65-byte point; a key that does not
  have that prefix is rejected.
- `base64` 0.22 decodes the embedded key and the firmware signature field with
  strict padding, like Python's `b64decode(validate=True)`. It is also already
  in the tree.

## Consequences

- No pure-Rust `p256`/`ecdsa`/`sha2` stack is added.
- Tests sign their own manifests with `ring`'s key generation; no private key
  is stored in the repository.
