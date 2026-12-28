# Demonstral

Show an AI agent how you do a task, one meaningful interaction at a time.

Demonstral is a macOS desktop app in early development. You can create, open and delete named drafts in the library, set a draft up by checking permissions and choosing a window, and start, pause, resume and stop a recording. A recording keeps clicks, double-clicks, right-clicks, scrolling and drags, with screenshots of the chosen window from before and after, and turns each into a step that you can review and edit. **Recording has only been tested with a stand-in for macOS. Other interactions, redaction and export are not implemented yet.** See [`PRODUCT.md`](PRODUCT.md) for intent and status.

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

Two further tests render the screens and the recorder panel off screen in light and dark. They need a GPU, so they are run separately:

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
| `crates/model` | Editable workflow (goal, steps, approval gates and review decisions so far) and stable IDs |
| `crates/policy` | Which apps and windows may be recorded, and when a recording must be suspended |
| `crates/engine` | Session state machine, what a recording accepts at any moment, which screenshots are evidence, and observed events |
| `crates/storage` | Durable sessions, assets and recovery |
| `crates/exporter` | Deterministic, portable workflow bundles |
| `crates/platform` | macOS adapter: permissions, the window list, the outline, the guard that watches the chosen window, the observer that captures what is done with the mouse, and the camera that takes screenshots. The only place for capture code |
| `crates/app` | GPUI desktop app |
| `crates/boundaries` | Test that the first five never depend on GPUI or macOS capture code |

`exporter` holds only a starting point today.

## Setting up a recording

Opening a draft shows the three macOS permissions recording needs, the open windows to choose from, and the excluded apps. The chosen window is outlined on screen. While the screen is open, Demonstral reads permission status and the window list once a second; it does not observe input or take screenshots. macOS asks for a permission only after you press Open Settings.

The chosen window is not saved, because macOS window IDs do not outlast the window. A session is therefore "Ready to record" only while its setup screen is open, and otherwise a draft.

Password managers and macOS security prompts are always excluded. They are recognised by bundle ID and also by name; the list is in `crates/policy/src/exclusion.rs`. Except for the two Apple apps, the IDs have not been checked against installed copies. An app without a bundle ID cannot be chosen, because it cannot be checked.

## Recording

Start recording opens a small panel that stays above other apps. It shows the state, the chosen window, elapsed time, active time (without pauses) and the number of steps, with Pause or Resume and Stop. The main window has the same controls. Times come from a clock that stands still while the Mac is asleep.

Pause and stop take effect in memory at once, and are then saved in the background. Anything observed before a pause or stop but delivered after it is dropped, even if recording has resumed by then. All that is kept of a pause is when it started and ended, and a generic reason.

Closing the panel, closing the main window or quitting stops the recording and saves it for review. If saving fails, the recording ends as interrupted, the panel says why, and what was already saved can still be opened.

### Automatic suspension

About ten times a second during a recording, Demonstral checks whether the chosen window is safely in use. If not, it suspends the recording at once and the panel says why:

| Reason | How recording goes on |
|---|---|
| Another window is active, including Demonstral's own main window | By itself, on returning to the chosen window |
| It is unclear whether something in front belongs to the chosen window: a menu, dialog, popover or other window that is not [tied to it](#menus-sheets-and-dialogs), whichever app it belongs to | By itself, once only the chosen window and what is tied to it are in use |
| A macOS permission was turned off | Press Resume, once it is on again |
| The chosen window closed | It cannot; press Stop |
| A secure field has focus | Press Resume, once it does not |
| An app turned on secure keyboard entry | Press Resume, once it is off |
| The checks failed, for example because the app cannot report which control has focus, or none finished for a second | Press Resume, once they work |

Resume is refused, with the reason, while the cause remains. A manual pause never ends by itself, and pressing Pause while suspended prevents an automatic resume. A recording starts out suspended, until the chosen window is active. All that is kept of a suspension is when it started and ended, and the kind of reason.

The checks read permission status, the window list, which app is active, which of its windows and controls has focus, and whether that control is a secure field. They never read what a field contains. **They have only been tested with a stand-in for macOS**; [`docs/capture-trial.md`](docs/capture-trial.md#the-guard-during-a-recording) lists their limits.

### Menus, sheets and dialogs

A menu, sheet or dialog is recorded with the chosen window only if macOS Accessibility shows that it is inside that window. Opening one does not suspend the recording, and what is done in it becomes steps.

- **Usually tied:** pop-up menus, context menus and their submenus, and sheets.
- **Never tied:** menus of the menu bar, which belong to the whole app; dialogs that do not say which window they belong to; popovers and suggestion lists; other windows; and anything shown by another process. The last includes macOS security prompts, also inside a sheet of the app, and usually Open and Save panels. All of these suspend. Something another process shows is found if it is at least 40 points wide and high and not covered.
- **Just opened:** a new window of the chosen app has a quarter of a second to become clear. Nothing is captured from it until then.

### Clicks, scrolling and drags

From Start to Stop, Demonstral watches the mouse buttons and scrolling through a passive macOS event tap that asks for no keyboard events, and for movement only while a button is held. For an interaction in the chosen window, or in something tied to it, it saves:

- the time, the app and the window title
- the control's role, label and bounds, measured from the window's top left corner even in a menu or sheet that extends beyond it, and that they came from macOS Accessibility
- an image of the window from before and one from after, or the reason why there is none

If the window is certain but no control can be identified, it saves the point within the window instead, marked as fallback evidence with "secure-field check unavailable". It never makes up a role or label.

- **Not looked up:** anything done in another window, on the recorder panel, or while paused or suspended.
- **Secure fields:** the check comes first. Clicking in one, or scrolling or dragging that begins over one, suspends the recording, and nothing about it is kept.
- **Not certain to be safe:** if the app does not answer, or the menu or sheet that was used has closed before it could be looked up, the interaction is left out and that moment is marked incomplete. The same happens if input arrives faster than it can be handled, a second button is pressed or something is scrolled while a button is held, macOS stops reporting input, or recording pauses or stops before a press has been checked and released. The session then says when interactions may be missing.
- **Broken off:** if recording pauses, suspends or stops during a drag, or within half a second of scrolling, the step keeps what was seen until then and is marked "Incomplete". Nothing from afterwards is added.

What counts as one step:

- **Double-click:** two clicks that macOS counts as one double-click, with the target and the image from before of the first. A third click in a row is a step of its own.
- **Right-click:** a click with the right button, or with Control held down.
- **Scroll:** everything scrolled in one window until nothing has been scrolled for 500 ms, or something else is done. It keeps the start and end time and how many points were scrolled in each direction. That is what the mouse or trackpad asked for; the content can have moved less.
- **Drag:** a press that moves 4 points or more before it is released; less is a click. It keeps the start, the end and at most 64 points of the path, relative to where the window was when the drag began. The path can lead out of the window. What it was dropped on is not looked up.

Moving the pointer without a button held is never observed.

Stopping gives each saved interaction a step, with a first instruction such as "Click “Approve” (button)".

### Screenshots

While recording, and never while paused or suspended, Demonstral takes a screenshot of the chosen window about twice a second. It shows that window with the menus, sheets and dialogs tied to it, and nothing else: no other window, pointer or recorder panel. If one of them extends beyond the window, the image is larger and whatever none of them covers is blank. There is no image while the window and a menu are on displays of different scales. At most 3 are in memory at once, including one being taken and those still being saved. Only the evidence of an interaction is written to disk.

- **Before:** the last one that was finished before the button went down, and begun no more than 1 second before that.
- **After:** the first one, up to 2 seconds after the release or the last scrolling, that is identical to the one before it. If there is none, or the window is used again first, the last one in that time is kept and labelled "did not settle". A blinking text cursor or an animation is enough for that.
- **Unavailable:** if no screenshot qualifies, the step says why.

Any click, scrolling or drag in the window ends the wait. Typing is not observed, so an image from after can also show its effect.

Pausing, suspending or stopping drops every screenshot that is not evidence, and one being taken. An interaction that was still waiting is saved without its image from after. After each screenshot Demonstral also checks again whether the window is safely in use, and if not, drops it and suspends.

An interaction is saved, and counted under Steps, once its image from after is known and it can no longer become a double-click. That takes up to about 2.5 seconds after it ended, or longer if the double-click speed is set very slow in System Settings, and a crash in that time loses it.

Images are PNG files without metadata, and identical ones share a file. The journal has the time, window number, size in pixels, scale and position on screen for each use. **Screenshots can show anything that was in the window, including text you typed.** On macOS 14.0 and 14.1 there are no images, because those versions cannot leave out other windows.

## Reviewing

Opening a finished recording shows its steps on the left, the evidence of the selected step in the centre, and what you can edit on the right. In a window under 900 by 560 points they are stacked instead.

- **Evidence:** the images from before and after, each with its time, or the reason why there is none; and the action, time, app, window and target. The target is outlined on the image from before, or on the one from after if that is the only one. Fallback evidence is marked as a point, not as a control.
- **Text:** the goal, and for each step a title, instruction, rationale, expected outcome and observed outcome. Expected outcomes are labelled human-authored, and observed outcomes human-confirmed. Neither is ever filled in from the recording.
- **Approval gate:** a name and an instruction for a point where an agent has to stop and ask.
- **Decision:** every step starts as "Needs review", and can be marked reviewed or excluded. Editing a reviewed step returns it to "Needs review".

Edits are saved shortly after you stop typing, and when you leave the screen or quit. If saving fails, the screen says so and leaving asks first. Editing never changes the journal of recorded events.

**Screenshots and labels can contain confidential information, including text you typed.** Demonstral does not detect it, and cannot remove it from a recording yet, other than by deleting the whole demonstration.

In the step list, Up, Down, Home and End select a step. With the evidence focused, Up, Down, Page Up and Page Down scroll it.

## Where sessions are kept

Each demonstration is a folder in `~/Library/Application Support/Demonstral/Sessions`, which only your macOS user can read:

| File | Content |
|---|---|
| `session.json` | Name, dates and state |
| `workflow.json` | What you wrote and decided: the goal, and the text, approval gate and review decision of each step |
| `journal.jsonl` | When recording started, paused, resumed and stopped, what was observed, and when something may be missing. One record per line, in order |
| `assets/` | Captured images, named by asset ID |

The apps you block are kept beside that folder, in `blocked-apps.json`, and apply to every demonstration. If that file cannot be read, no window can be chosen.

The JSON documents carry a schema version, and are replaced in one step so a crash cannot leave half a file. A journal record counts as saved once it is synced to disk. If Demonstral is killed during a recording, the next start keeps every saved record, ignores one that was cut short, and marks the session interrupted. Sessions that are damaged, or that come from a newer version, are explained and left unchanged.

Demonstral's text fields do not support copy or paste, because the app never reads the clipboard.

GPUI is pinned to exactly 0.3.0, because it is pre-1.0 and changes between releases. Its `runtime_shaders` feature is on: shaders compile when the app launches, which removes the need for full Xcode at build time.

What a person has and has not tried on a real Mac is recorded in [`docs/real-mac-checklist.md`](docs/real-mac-checklist.md).

The fonts in `brand/typography` are under the SIL Open Font License. Their notices are copied into the app at `Contents/Resources/Licences`.
