# Releasing OctoPad

CI checks and releases are split into two workflows, matching `octopad-firmware`:

| Trigger | Workflow | What happens |
|---------|----------|--------------|
| Push to `main` (non-docs) or pull request | `.github/workflows/ci.yml` | `set_version.py --check`, `fmt`, `clippy`, `test` |
| Push tag `vX.Y.Z` (or `workflow_dispatch`) | `.github/workflows/release.yml` | verifies tag matches `Cargo.toml`, checks, builds Windows + Linux, signs `latest.json`, publishes release |

OctoPad uses strict **Semantic Versioning 2.0** (`X.Y.Z`). `[workspace.package] version`
in `Cargo.toml` is the single source of truth; CI never rewrites versions behind your back.

## Cutting a release

```sh
python3 scripts/set_version.py X.Y.Z   # updates Cargo.toml and Cargo.lock
git add Cargo.toml Cargo.lock
git commit -m "chore: release vX.Y.Z"
git tag vX.Y.Z
git push origin main vX.Y.Z
```

A release holds:

- `OctoPad-Setup-<version>.exe`: Windows installer (per user, no admin).
- `octopad_<version>_amd64.deb`: Debian/Ubuntu (`sudo apt install ./octopad_…deb`).
- `octopad-<version>-linux-x86_64.tar.gz`: other Linux (`install.sh` inside).
- `SHA256SUMS.txt`, `latest.json`, `latest.json.sig`.

## How users get it

Download from the Releases page and install. A copy that is already
installed checks `…/octopad-rs/releases/latest/download/latest.json` once a day
(and from Settings → Updates → Check), shows the update toast and installs it. On
Debian and Ubuntu that is `pkexec apt-get install` on the verified `.deb`, so the
system asks for the password, and the app starts again after it quits. The Linux
archive stays a manual download: a copy installed from it shows the new version
but says to get it from the release page.

`.deb` copies older than this feature show the update but cannot install it;
they need one manual `sudo apt install ./octopad_…deb`.

## Two feeds

| Feed | Repository | Carries | Signed with |
|------|------------|---------|-------------|
| `…/octopad/releases/latest/download/latest.json` | Python app | legacy pad firmware (and the Python installers) | `app-2026` |
| `…/octopad-rs/releases/latest/download/latest.json` | this one | the Rust app (`rust-windows`, `rust-linux`) | `rust-app-2026` |

Asset keys `rust-windows` and `rust-linux` are kept so existing installed copies
always receive updates seamlessly. An empty or unreachable Rust feed means "no
app update", never an error.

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

## Verify a published release

```sh
gh release download vX.Y.Z --repo SamVivan1/octopad-rs --dir /tmp/release
python3 packaging/release/release_manifest.py --verify /tmp/release
```

## If something is wrong

Never edit a published release; bump the patch version (`scripts/set_version.py`),
commit, tag, and push the next release.

## Rotating the key

Ship the new public key in `keys.rs` next to the old one in a release signed
with the old key, then sign later releases with the new one (`--key-id`).
