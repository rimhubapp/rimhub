# Releasing RimHub

The release workflow builds a Windows x64 NSIS installer with cargo-packager
0.11.8. It signs the installer with minisign and verifies the signature against
the public key embedded in RimHub before creating a GitHub draft release.

## Configure the signing key once

1. Install the packager with `cargo install cargo-packager --version 0.11.8 --locked`.
2. Generate the key in a private location **outside the repository**. For example,
   in PowerShell run
   `cargo packager signer generate --path "$env:USERPROFILE\rimhub-updater.key"`.
   Enter a strong password at the prompt. The command writes the encrypted private
   key to that path and the public key to `rimhub-updater.key.pub` beside it.
3. In `rimhubapp/rimhub` under **Settings → Secrets and variables → Actions**,
   set the repository secret `RIMHUB_UPDATER_PRIVATE_KEY` to the full contents
   of the private key file. Set `RIMHUB_UPDATER_PRIVATE_KEY_PASSWORD` to its
   password. Keep a secure backup of the key and password. Commit only the public key.
4. Replace `rimhub/keys/updater.pub` with the exact contents of
   `rimhub-updater.key.pub` and commit it before creating a release tag.
   Keep the cargo-packager base64 encoding. The key in
   `rimhub/tests/fixtures/update/` is for tests only.

Builds with the placeholder key have in-app update checks disabled. Users of
those builds need to install the first signed release manually. Existing installs
trust the public key shipped with them. Changing the key requires those users to
install a build with the new public key manually.

## Create a release

1. Set the stable version in `rimhub/Cargo.toml`, update `rimhub/Cargo.lock`,
   and run `cargo fmt --check`, `cargo clippy --all-targets` and `cargo test`
   in `rimhub/`. Commit the version bump.
2. Push a matching tag such as `v0.1.0` to `rimhubapp/rimhub`. The workflow
   builds the installer and attaches it, its `.sig`, and `latest.json` to a
   draft with generated release notes.
3. Review the draft and install the draft's setup executable on a Windows x64
   test machine. If you edit the release notes, update the `notes` field in
   `latest.json` too. Publish it as a stable release and mark it as latest.
   RimHub reads `latest.json` from the latest published release.
   Players on the Beta channel also take a published pre-release that has one (the
   workflow takes only plain tags such as `v0.2.0`; for a beta, tick "pre-release" on the draft).

The minisign signature authenticates the updater download. Windows Authenticode
signing is separate and is currently unconfigured.
