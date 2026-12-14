# Releasing OctoPad (Rust)

A stable release is a `v<version>` tag whose version equals the crate version
in `Cargo.toml`. `.github/workflows/release.yml` builds the Windows installer
(Inno Setup, `packaging/windows/octopad.iss`) and the Linux archive, signs this
repository's own `latest.json`, and publishes the release.

## Two feeds

| Feed | Repository | Carries | Signed with |
|------|------------|---------|-------------|
| `…/octopad/releases/latest/download/latest.json` | Python app | pad firmware (and the Python installers) | `app-2026` |
| `…/octopad-rs/releases/latest/download/latest.json` | this one | the Rust app (`rust-windows`) | `rust-app-2026` |

The app takes firmware from the first and app updates only from the second. A
failing or empty Rust feed means "no app update", never an error. The Linux
archive is a manual download: the app cannot install it yet, so it is not in
the feed.

## One-time setup

1. The private key `rust-app-2026.key.pem` was generated once; its public half
   is `RUST_APP_2026` in `crates/octopad-core/src/update/keys.rs`. **Back the
   private file up offline.** Without it no installed Rust app accepts another
   update.
2. In GitHub, create the environment `release` (required reviewers, limited to
   `v*` tags) and add the key as a secret:
   ```sh
   gh secret set RUST_APP_SIGNING_KEY --env release < rust-app-2026.key.pem
   ```
3. Restrict who can create `v*` tags.

## Cutting a release

1. Set `version` in the workspace `Cargo.toml`, commit.
2. Tag `vX.Y.Z`, push the tag, approve the `release` environment.

The job tests on both systems, builds, signs, **verifies** the manifest against
the committed public key, creates a draft, uploads everything and publishes
last. A published release is never edited: fix forward with a new version.

## Verify a published release

```sh
gh release download vX.Y.Z --repo SamVivan1/octopad-rs --dir /tmp/release
python3 packaging/release/release_manifest.py --verify /tmp/release
```

## Rotating the key

Ship the new public key in `keys.rs` next to the old one in a release signed
with the old key, then sign later releases with the new one (`--key-id`).
