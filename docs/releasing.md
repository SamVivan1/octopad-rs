# Releasing OctoPad (Rust rewrite)

There is nothing to do by hand. `.github/workflows/ci.yml` runs on every push
to `main`:

| Push | What happens |
|------|--------------|
| pull request, or docs-only (`docs/**`, `*.md`, `tools/**`) | fmt, clippy, tests only |
| anything else | the checks, then a release `v<major>.<minor>.<commit count>` |

A release holds:

- `OctoPad-Setup-<version>.exe`: Windows installer (per user, no admin).
- `octopad_<version>_amd64.deb`: Debian/Ubuntu (`sudo apt install ./octopad_…deb`).
- `octopad-<version>-linux-x86_64.tar.gz`: other Linux (`install.sh` inside).
- `SHA256SUMS.txt`, `latest.json`, `latest.json.sig`.

`<major>.<minor>` is `version` in the workspace `Cargo.toml` (change it for a
bigger release); the patch number is the commit count, so versions only grow.
The version is stamped in CI and not committed back.

## How users get it

Download from the Releases page and install. A copy that is already
installed checks `…/octopad-rs/releases/latest/download/latest.json` once a day
(and from Updates → Check), shows the update toast and installs it. On
Debian and Ubuntu that is `pkexec apt-get install` on the verified `.deb`, so the
system asks for the password, and the app starts again after it quits. The Linux
archive stays a manual download: a copy installed from it shows the new version
but says to get it from the release page.

`.deb` copies older than this feature show the update but cannot install it;
they need one manual `sudo apt install ./octopad_…deb`.

## Two feeds

| Feed | Repository | Carries | Signed with |
|------|------------|---------|-------------|
| `…/octopad/releases/latest/download/latest.json` | Python app | pad firmware (and the Python installers) | `app-2026` |
| `…/octopad-rs/releases/latest/download/latest.json` | this one | the Rust app (`rust-windows`, `rust-linux`) | `rust-app-2026` |

The app takes firmware from the first and app updates only from the second. An
empty or unreachable Rust feed means "no app update", never an error.

## One-time setup

1. The private key `rust-app-2026.key.pem` was generated once; its public half
   is `RUST_APP_2026` in `crates/octopad-core/src/update/keys.rs`. **Back the
   private file up offline.** Without it no installed app accepts another
   update.
2. Add it as a repository secret (without it the publish job stops with a
   clear error and nothing is released):
   ```sh
   gh secret set RUST_APP_SIGNING_KEY --repo SamVivan1/octopad-rs < rust-app-2026.key.pem
   ```
3. Optional: protect `main` so only reviewed code is released, since every push
   to it publishes.

## Verify a published release

```sh
gh release download vX.Y.Z --repo SamVivan1/octopad-rs --dir /tmp/release
python3 packaging/release/release_manifest.py --verify /tmp/release
```

## If something is wrong

Never edit a published release; push a fix, which becomes the next version.

## Rotating the key

Ship the new public key in `keys.rs` next to the old one in a release signed
with the old key, then sign later releases with the new one (`--key-id`).
