# Demonstral

Show an AI agent how you do a task, one meaningful interaction at a time.

Demonstral is a macOS desktop app in early development. You can create, open and delete named drafts in the library; **recording, review and export are not implemented yet**. See [`PRODUCT.md`](PRODUCT.md) for intent and status.

## Prerequisites

- An Apple Silicon Mac with macOS 14 or later. Builds have only been run on macOS 26.2 so far; other versions are untested.
- Apple's Command Line Tools: `xcode-select --install`. Full Xcode is not needed.
- [rustup](https://rustup.rs). It installs the Rust version pinned in `rust-toolchain.toml` the first time you run `cargo`.
- Network access for the first build, to download crates.

## Check

```sh
./scripts/check
```

This runs the format check, clippy with warnings denied, every test that needs no macOS permission, a signed debug build of the app, and a build of the fixture app. CI runs the same script.

One further test renders every screen off screen in light and dark. It needs a GPU, so it is run separately:

```sh
DEMONSTRAL_RENDER_DIR=/tmp cargo test -p demonstral-app -- --ignored
```

## Build and open the app

```sh
./scripts/bundle
open target/release/Demonstral.app
```

Add `--debug` for a faster, unoptimised build in `target/debug`.

### Signing

The app is signed ad-hoc by default. **After a rebuild, macOS may treat an ad-hoc signed app as a different app and ask for its permissions again.** To avoid that, sign with a certificate from your keychain (a self-signed code signing certificate is enough):

```sh
security find-identity -v -p codesigning
DEMONSTRAL_SIGNING_IDENTITY="Your identity name" ./scripts/bundle
```

The bundle ID, `io.github.owain-williams.demonstral`, stays the same between builds. It may change before a public release. The app is not notarised, so it is for local use only.

## Fixture app

A separate native app with made-up content, for testing capture:

```sh
./scripts/fixture
```

[`fixture/README.md`](fixture/README.md) lists each control and the situation it tests.

## Capture probe

A developer tool that tries the macOS capture APIs on the fixture. It is a Cargo example and is not part of the app:

```sh
cargo run -p demonstral-platform --example probe -- "Fixture Controls"
```

[`docs/capture-trial.md`](docs/capture-trial.md) explains how to run it, what it found and which APIs capture will use.

## Layout

| Crate | Responsibility |
|---|---|
| `crates/model` | Editable workflow (goal and steps so far) and stable IDs |
| `crates/policy` | What may be captured, kept and disclosed |
| `crates/engine` | Session state machine and observed events |
| `crates/storage` | Durable sessions, assets and recovery |
| `crates/exporter` | Deterministic, portable workflow bundles |
| `crates/platform` | macOS adapter; the only place for capture code |
| `crates/app` | GPUI desktop app |
| `crates/boundaries` | Test that the first five never depend on GPUI or macOS capture code |

`policy`, `exporter` and `platform` hold only a starting point today.

## Where sessions are kept

Each demonstration is a folder in `~/Library/Application Support/Demonstral/Sessions`, which only your macOS user can read:

| File | Content |
|---|---|
| `session.json` | Name, dates and state |
| `workflow.json` | What you wrote: the goal and steps |
| `journal.jsonl` | What was observed, one record per line, in order |
| `assets/` | Captured images, named by asset ID |

Both JSON documents carry a schema version, and are replaced in one step so a crash cannot leave half a file. A journal record counts as saved once it is synced to disk. If Demonstral is killed during a recording, the next start keeps every saved record, ignores one that was cut short, and marks the session interrupted. Sessions that are damaged, or that come from a newer version, are explained and left unchanged.

Demonstral's text fields do not support copy or paste, because the app never reads the clipboard.

GPUI is pinned to exactly 0.3.0, because it is pre-1.0 and changes between releases. Its `runtime_shaders` feature is on: shaders compile when the app launches, which removes the need for full Xcode at build time.

What a person has and has not tried on a real Mac is recorded in [`docs/real-mac-checklist.md`](docs/real-mac-checklist.md).

The fonts in `brand/typography` are under the SIL Open Font License. Their notices are copied into the app at `Contents/Resources/Licences`.
