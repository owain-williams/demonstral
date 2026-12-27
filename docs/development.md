# Developing Demonstral

## Prerequisites

- An Apple Silicon Mac running macOS 14 or later.
- Xcode Command Line Tools: `xcode-select --install`. Full Xcode is not needed,
  because GPUI compiles its Metal shaders when the app launches.
- [rustup](https://rustup.rs). It installs the Rust version pinned in
  `rust-toolchain.toml` the first time you run `cargo`.
- Network access for the first build, to download dependencies. To download them
  ahead of time, run `cargo fetch --locked`.

## Check

```sh
./scripts/check
```

This runs the format check, Clippy with warnings denied, every test and an app
build. It needs no macOS permissions. GitHub Actions and Orkestrion run the same
script.

## Run

`cargo run -p demonstral` starts a development build. It has no app icon or bundle
ID, so use the bundle for anything that involves macOS permissions.

## Build the app bundle

```sh
./scripts/bundle
open target/bundle/Demonstral.app
```

| Property | Value |
|---|---|
| Architecture | Apple Silicon (`arm64`) only |
| Bundle ID | `io.github.owain-williams.demonstral` |
| Minimum macOS | 14.0 |

macOS ties granted permissions to the bundle ID and signature, so changing the
bundle ID discards them.

### Signing identity

The bundle is ad-hoc signed by default. **Ad-hoc signing may cause macOS to ask for
permissions again after a rebuild**, because each build has a different signature.

To keep permissions between rebuilds, sign with a certificate from your keychain:

```sh
security find-identity -v -p codesigning
DEMONSTRAL_SIGNING_IDENTITY="Name of the certificate" ./scripts/bundle
```

You can create a self-signed certificate in Keychain Access with **Certificate
Assistant > Create a Certificate**, choosing the **Code Signing** type. Developer ID
signing and notarisation are not set up.

## Crates

| Crate | Responsibility | May use GPUI | May use macOS capture code |
|---|---|---|---|
| `crates/model` | Workflow document model | No | No |
| `crates/policy` | Privacy and scope rules | No | No |
| `crates/engine` | Ordering captured observations | No | No |
| `crates/storage` | Local session persistence | No | No |
| `crates/exporter` | Workflow bundle export | No | No |
| `crates/platform-macos` | macOS platform adapter | No | Yes, and nowhere else |
| `crates/app` | GPUI desktop app | Yes | No |
| `crates/boundary-check` | Tests the first five rows | No | No |

`boundary-check` runs with the other tests. It follows every direct and transitive
dependency of the first five crates, and fails if one reaches GPUI, the platform
adapter or a macOS capture binding. The rules for the platform adapter and the app
are conventions; no test enforces them. If you add a new kind of macOS binding, add
its name to `FORBIDDEN_PREFIXES` in `crates/boundary-check/src/lib.rs`.

## Pinned versions

- Rust: `rust-toolchain.toml`.
- GPUI: exact versions of `gpui` and `gpui_platform` in `Cargo.toml`. Upgrade both
  together, because releases before 1.0 can break the API.
- Everything else: `Cargo.lock`.

## Real-Mac checks

Automated checks cannot show that the app works on a Mac. Record those results in
[real-mac-checklist.md](real-mac-checklist.md).
