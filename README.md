# Demonstral

Show an AI agent how you do a task, one meaningful interaction at a time.

Demonstral is a macOS desktop app in early development. You can create, open and delete named drafts in the library, set a draft up by checking permissions and choosing one or more windows, and start, pause, resume and stop a recording. A recording keeps clicks, double-clicks, right-clicks, scrolls and drags, with screenshots of the window from before and after, and notes when you changed to another chosen window, where the keyboard focus went and where text may have been entered, but never what was typed. You can mark a moment yourself with a checkpoint, and pause from any app with a shortcut. Each of these becomes a step that you can review on a timeline, play back, edit, annotate, redact and permanently delete. A reviewed recording can be previewed and exported as a folder, a ZIP file or a single text-only Markdown file, which are readable without Demonstral. **Recording has only been tested with a stand-in for macOS, and export with synthetic recordings. Other interactions are not implemented yet.** See [`PRODUCT.md`](PRODUCT.md) for intent and status.

## Prerequisites

- An Apple Silicon Mac with macOS 14 or later. Builds have only been run on macOS 26.2 so far; other versions are untested.
- Apple's Command Line Tools: `xcode-select --install`. Full Xcode is not needed.
- [rustup](https://rustup.rs). It installs the Rust version pinned in `rust-toolchain.toml` the first time you run `cargo`.
- Network access for the first build, to download crates.

## Check

```sh
./scripts/check
```

This runs the format check, clippy with warnings denied, every test that needs no macOS permission, a signed debug build of the app, a check that the built app cannot reach a network, and a build of the fixture app. CI runs the same script.

Two further tests render the screens and the recorder panel off screen in light and dark. They need a GPU, so they are run separately:

```sh
DEMONSTRAL_RENDER_DIR=/tmp cargo test -p demonstral-app -- --ignored renders_
```

To compare storage and response times of a long recording with an earlier run, on a Mac with a GPU:

```sh
./scripts/baseline
```

It records 1,000 synthetic interactions over a simulated two hours. [`docs/baseline.md`](docs/baseline.md) has the recorded baseline and what it does and does not say. The figures are not a performance claim.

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
| `crates/model` | Editable workflow (goal, workflow details, named inputs, steps, branch notes, approval gates, annotations of images, review decisions and the final confirmation so far), undo and redo, what remains before an export, and stable IDs |
| `crates/policy` | Which apps and windows may be recorded, and when a recording must be suspended |
| `crates/engine` | Session state machine, what a recording accepts at any moment, which screenshots are evidence, observed events, and their timeline |
| `crates/storage` | Durable sessions, assets and recovery |
| `crates/exporter` | Deterministic, portable workflow bundles as a folder or ZIP file, text-only Markdown, and drawing annotations into images. Their JSON Schemas are in `schemas/bundle` |
| `crates/platform` | macOS adapter: permissions, the window list, the outline, the guard that watches the chosen windows, the look at which control has the keyboard focus, the observer that captures clicks, the camera that takes screenshots, the two shortcuts that work in any app, and the reduced-motion preference. The only place for capture code |
| `crates/app` | GPUI desktop app |
| `crates/boundaries` | Test that the first five never depend on GPUI or macOS capture code |

## Setting up a recording

Opening a draft shows the three macOS permissions recording needs, the open windows to choose from, and the excluded apps. You can choose several windows, from one app or more; choosing one again removes it. Each chosen window is outlined on screen and numbered in the order you chose it. If one closes, it is dropped and the screen says so. While the screen is open, Demonstral reads permission status and the window list once a second; it does not observe input or take screenshots. macOS asks for a permission only after you press Open Settings.

The chosen windows are not saved, because macOS window IDs do not outlast the window. A session is therefore "Ready to record" only while its setup screen is open, and otherwise a draft.

Password managers and macOS security prompts are always excluded. They are recognised by bundle ID and also by name; the list is in `crates/policy/src/exclusion.rs`. Except for the two Apple apps, the IDs have not been checked against installed copies. An app without a bundle ID cannot be chosen, because it cannot be checked.

## Recording

Start recording opens a small panel that stays above other apps. It shows the state, the chosen window in use, elapsed time, active time (without pauses) and the number of steps, with Pause or Resume, Stop and Checkpoint. The main window has the same controls, apart from Checkpoint. Times come from a clock that stands still while the Mac is asleep.

Pause and stop take effect in memory at once, and are then saved in the background. Anything observed before a pause or stop but delivered after it is dropped, even if recording has resumed by then. All that is kept of a pause is when it started and ended, and a generic reason.

Closing the panel, closing the main window or quitting stops the recording and saves it for review. If saving fails, the recording ends as interrupted, the panel says why, and what was already saved can still be opened.

### Shortcuts in any app

During a recording, **Control-Option-Command-P** does what the Pause or Resume button on the panel would do at that moment, whichever app is active. Everything about pausing above applies to it too, and Resume is refused for the same reasons, which the panel then shows.

**Control-Option-Command-R** moves the keyboard to the panel, so that Checkpoint and the other buttons can be used without a mouse, while the app you are recording stays active and recording goes on. Pressing it again, or Escape, gives the keyboard back.

macOS tells Demonstral only about these two combinations (Carbon hot keys), so no other key is observed. They are registered from Start until the recording ends, each only if no other app has it. If macOS refuses one, the panel and the main window say so, and their buttons go on working. P and R are the keys at those places on a US keyboard, which have other letters on some layouts, such as Dvorak.

### Checkpoints

**Checkpoint** on the panel marks a moment that no click would, such as a result or something that appears while the pointer hovers. You can first write a label for it; Return in that field adds the checkpoint without moving the pointer.

- **Saved:** the time, the app and title of the chosen window in use, your label, and one image: the last screenshot of that window from the second before, or the reason why there is none. One from before the last click, scroll or drag is never used, so a checkpoint straight after one may have no image. In review and in an export the image is the one from after, and the one from before is marked unavailable.
- **The label is yours,** so it is marked human-authored in review and in exports. It also becomes the step's first instruction. Without one, that is "Checkpoint", which is not marked human-authored.
- **Not recorded:** the click on the panel itself.
- **Unavailable** while paused or suspended. What you wrote as a label stays there until it is used.
- A click or scroll just before it no longer waits for its image from after, as with any next interaction.

**Both have only been tested with a stand-in for macOS**, apart from registering the pause shortcut; see CK-01 to CK-13 and KV-02 to KV-07 in the [checklist](docs/real-mac-checklist.md).

### Several windows

Going from one chosen window to another does not interrupt the recording. It adds one "window change" step, and the panel shows the new window. Coming back from a window you did not choose adds one only if you return to a different chosen window than before. An image from before is never one of the window used earlier: if a click is what brought a window to the front, there is no image from before it.

If a window of an app you are recording is active but not chosen, the recording is suspended and the panel offers **Add this window**. It names neither the window nor its app, and nothing in the window is captured before you press the button. Adding it leaves a "scope change" step, and recording goes on when you return to the window. A window cannot be added if its app is excluded, even if you blocked it only after the start, or if it has closed. There is no offer when Demonstral cannot tell for certain which window is in front, and none for apps of which you chose no window. Windows cannot be removed during a recording.

**This has only been tested with a stand-in for macOS**; see MW-01 to MW-12 in the [checklist](docs/real-mac-checklist.md).

### Automatic suspension

About ten times a second during a recording, Demonstral checks whether one of the chosen windows is safely in use. If not, it suspends the recording at once and the panel says why:

| Reason | How recording goes on |
|---|---|
| Another window is active, including Demonstral's own main window | By itself, on returning to any chosen window |
| It is unclear whether something in front belongs to a chosen window: a menu, dialog, popover or other window that is not [tied to it](#menus-sheets-and-dialogs), whichever app it belongs to | By itself, once only a chosen window and what is tied to it are in use |
| A macOS permission was turned off | Press Resume, once it is on again |
| The chosen window in use closed | Go to another chosen window and press Resume. If there is none, press Stop |
| A secure field has focus | Press Resume, once it does not |
| An app turned on secure keyboard entry | Press Resume, once it is off |
| The checks failed, for example because the app cannot report which control has focus, or none finished for a second | Press Resume, once they work |

Resume is refused, with the reason, while the cause remains. A manual pause never ends by itself, and pressing Pause while suspended prevents an automatic resume. A recording starts out suspended, until a chosen window is active. All that is kept of a suspension is when it started and ended, and the kind of reason.

The checks read permission status, the window list, which app is active, which of its windows and controls has focus, and whether that control is a secure field. They never read what a field contains. **They have only been tested with a stand-in for macOS**; [`docs/capture-trial.md`](docs/capture-trial.md#the-guard-during-a-recording) lists their limits.

### Menus, sheets and dialogs

A menu, sheet or dialog is recorded with the chosen window only if macOS Accessibility shows that it is inside that window. Opening one does not suspend the recording, and clicks in it become steps.

- **Usually tied:** pop-up menus, context menus and their submenus, and sheets.
- **Never tied:** menus of the menu bar, which belong to the whole app; dialogs that do not say which window they belong to; popovers and suggestion lists; other windows; and anything shown by another process. The last includes macOS security prompts, also inside a sheet of the app, and usually Open and Save panels. All of these suspend. Something another process shows is found if it is at least 40 points wide and high and not covered.
- **Just opened:** a new window of a chosen app has a quarter of a second to become clear. Nothing is captured from it until then.

### Clicks, scrolls and drags

From Start to Stop, Demonstral watches the main and right mouse buttons and scrolling through a passive macOS event tap that asks for no keyboard events, and for pointer movement only while a button is held. For each of them in a chosen window, or in something tied to it, it saves:

- the time, the app and the window title
- the control's role, label and bounds, measured from the window's top left corner even in a menu or sheet that extends beyond it, and that they came from macOS Accessibility
- an image of the window from before and one from after, or the reason why there is none

| Step | When | Also saved |
|---|---|---|
| Click | The main button is released within 4 points of where it was pressed | |
| Double-click | macOS counts a second click in the same window, at the speed set in System Settings. It replaces the first click. A third is a click of its own | |
| Right-click | The same as a click, with the right button or with Control held | |
| Scroll | Something is scrolled. It ends after 500 ms without scrolling, or with a click. Momentum counts as scrolling | How far in each direction, in points as macOS reports them, and when it ended. The content may have reached its end before |
| Drag | The pointer moves 4 points or more while a button is held | Which button, when it ended, and the path from start to end, simplified to at most 64 points |

Other pointer movement is never observed. If recording pauses, is suspended or stops during a scroll or drag, what was known until then is saved and marked incomplete, and nothing after that is. The same happens if a drag leaves the area that the window, or the menu or sheet it began in, had at the start, also if the pointer returns. That includes moving or resizing a window that far. A scroll during which input was missed is marked incomplete too. A press that was not a drag yet leaves only a mark that something may be missing at that moment.

If the window is certain but no control can be identified, it saves the point within the window instead, marked as fallback evidence with "secure-field check unavailable". It never makes up a role or label.

- **Not looked up:** anything done in another window, on the recorder panel, or while paused or suspended.
- **Secure fields:** the check comes first. A click in one suspends the recording, and so does starting to scroll or drag with the pointer over one. Nothing about it is kept.
- **Not certain to be safe:** if the app does not answer, or the menu or sheet that was clicked has closed before it could be looked up, the click is left out and that moment is marked incomplete. The same happens if clicks arrive faster than they can be handled, macOS stops reporting them, or recording pauses or stops before a click has been checked. The session then says when clicks may be missing.
- **One at a time:** scrolling, or pressing the other button, while a button is held is not recorded. That moment is marked incomplete.
- **Choosing from a menu by dragging:** pressing a control, dragging to an item of its menu and releasing there is one drag that begins on the control. The item is not named, so write it in the instruction.
- **Modifier keys** other than Control are not noticed.

**This has only been tested with a stand-in for macOS.** See GS-01 to GS-13 in the [checklist](docs/real-mac-checklist.md).

Stopping gives each of them a step, with a first instruction such as "Click “Approve” (button)".

### Text entry and focus

Demonstral does not observe the keyboard, and never reads the clipboard or what a field contains. While recording, and never while paused or suspended, it asks macOS Accessibility about ten times a second which control of the chosen window in use has the keyboard focus.

- **A field for text gets the focus:** one step, "Text entry: needs your input", with the field's label or "label unavailable". It stays one step for as long as the focus stays there, also if you click in the field again. Whether anything was typed is not known.
- **Another control gets the focus,** such as with Tab: a step such as "Move the focus to “Approve” (button)". If it moved within half a second of a click, the click explains it and there is no extra step.
- **A secure field gets the focus:** the recording suspends, as above. There is no step, only the gap.
- **At Start and after each pause or suspension:** a text field that already has the focus gets a step, unless it had that step before the break. Another control does not.
- **No images:** these steps have none, because they could show what was typed. Images of clicks still can.
- **Limits:** a focus that lasts less than about a tenth of a second can be missed. A text area that cannot be edited is treated as a field, because telling it apart would take asking about its content; exclude that step. If looking fails for a second or longer, all of that time is marked incomplete.

**This has only been tested with a stand-in for macOS.** See TE-01 to TE-13 in the [checklist](docs/real-mac-checklist.md).

### Screenshots

While recording, and never while paused or suspended, Demonstral takes a screenshot of the chosen window in use about twice a second. It shows that window with the menus, sheets and dialogs tied to it, and nothing else: no other window, pointer or recorder panel. If one of them extends beyond the window, the image is larger and whatever none of them covers is blank. There is no image while the window and a menu are on displays of different scales. At most 3 are in memory at once, including one being taken and those still being saved. Only the evidence of a click, scroll, drag or checkpoint is written to disk.

- **Before:** the last one that was finished before the button went down, and begun no more than 1 second before that.
- **After:** the first one, up to 2 seconds after the release or the last scrolling, that is identical to the one before it. If there is none, or the window is used again or the focus moves without a click first, the last one in that time is kept and labelled "did not settle". A blinking text cursor or an animation is enough for that.
- **Unavailable:** if no screenshot qualifies, the step says why.

Clicks, scrolls, drags, checkpoints and focus changes that no click explains end the wait. Typing is not observed, so an image from after a click can also show its effect.

Pausing, suspending or stopping drops every screenshot that is not evidence, and one being taken. What was still waiting is saved without its image from after. After each screenshot Demonstral also checks again whether the window is safely in use, and if not, drops it and suspends.

Each is saved, and counted under Steps, once its image from after is known. That takes up to about 2.5 seconds, or longer for a click if a slow double-click speed is set, and a crash in that time loses it.

Images are PNG files without metadata, and identical ones share a file. The journal has the time, window number, size in pixels, scale and position on screen for each use. **Screenshots can show anything that was in the window, including text you typed.** On macOS 14.0 and 14.1 there are no images, because those versions cannot leave out other windows.

## Reviewing

Opening a finished recording shows its steps on the left, the evidence of the selected step in the centre, and what you can edit on the right. The timeline is below them. In a window under 900 by 680 points everything is stacked instead.

- **Evidence:** the images from before and after, each with its time, or the reason why there is none; and the action, time, app, window and target. The target is outlined on the image from before, or on the one from after if that is the only one. Fallback evidence is marked as a point, not as a control. For a scroll there is also how far it went in each direction. The path of a drag is drawn on the same image, from a dot to a ring. If it was cut short, the ring is labelled as the last recorded point. None of these marks are in exported images; the path and extent are in the exported text.
- **Text:** the goal, and for each step a title, instruction, rationale, expected outcome and observed outcome. Expected outcomes are labelled human-authored, and observed outcomes human-confirmed. Neither is ever filled in from the recording.
- **Text entry:** the step has no instruction until you write what to enter, which is labelled human-authored. Until then it cannot be marked reviewed. Leave private values out. If the value changes each time, "Use {{name}}" below the instruction links the step to a named input, which writes "Enter {{name}}." for you. If nothing was entered, exclude it.
- **Inputs:** named values that change each time the workflow is carried out. "Show inputs" under the goal opens them. Each has a name, a type (text, number, date, time, choice or yes/no), whether it is required, a description, and an optional example. A choice also lists its options. Write `{{name}}` in the goal, a workflow detail or any text of a step to refer to one.
    - Names can have letters, digits, spaces, `-` and `_`, and no two may be the same, also not if only upper and lower case differ. References have to match the name exactly.
    - Double braces that are only text need a backslash, as in `\{{name}}`. Demonstral adds it when a recorded label has them. In a recording made with an earlier version, add it yourself.
    - **Never enter a password, card number or other secret.** There is no type for one, and everything in an input is exported. An example has to be confirmed as safe to share, and again whenever it changes.
    - After you change a name that is in use, the screen says what still has the old one. "Change to {{name}}" updates all of it, and the reviewed steps this changes need review again. After you remove an input, what still refers to it is listed.
- **Workflow details:** trigger and context, prerequisites, app and version assumptions, required permissions, known limitations, final success criterion, manual verification and unresolved questions. "Show workflow details" under the goal opens them. All are optional. What is empty is shown as unspecified, there and in the export, and is never filled in for you.
- **Branch notes:** for each step, what to do or expect if something else happens, as an "if" and a "then". They are labelled human-authored and not observed, and change nothing about the recorded action, its time or its evidence. A note needs both parts before the step can be marked reviewed.
- **Approval gate:** a name and an instruction for a point where an agent has to stop and ask.
- **Decision:** every step starts as "Needs review", and can be marked reviewed or excluded. Editing a reviewed step returns it to "Needs review".

Edits are saved shortly after you stop typing, and when you leave the screen or quit. If saving fails, the screen says so and leaving asks first. Editing never changes the journal of recorded events; only deleting a step or redacting does.

**Screenshots and labels can contain confidential information, including text you typed.** Demonstral cannot find all of it automatically, and does not try to. Check every image and text yourself, and redact what should not be there, or delete the step or the whole demonstration.

In the step list, Up, Down, Home and End select a step, and Option with Up or Down moves it. With the evidence focused, Up, Down, Page Up and Page Down scroll it.

### Timeline and playback

The timeline shows the recording in its own time, whatever the order of the guide is now:

- **Above the line:** each step, checkpoint, and change of window or scope. A triangle marks incomplete evidence: an image that is unavailable, did not settle or is missing from the disk, or a scroll or drag whose end was not recorded.
- **Below the line:** idle gaps of 5 seconds or more, pauses and suspensions, and stretches in which something may have been missed. Time in which something may have been missed is never called idle. After you delete a step, its place counts as time without a recorded interaction.
- **At the end:** when the recording stopped or was interrupted. For an interrupted one, that is the last time that was saved.

Click a mark or stretch, or drag along the timeline, to go to that time. This selects the last step that had begun by then, or the first one if none had, and the line below the timeline says what was happening. Selecting a step in the list goes to its start. A step you added yourself has no time, so it is not on the timeline. With the timeline focused, Left and Right go from one item to the next, Shift with them goes by one second, Home and End go to either end, and Space plays or pauses.

**Play** goes through the recorded steps in the order they happened, at 0.5x, 1x, 2x or 4x. It is for review only: it changes what this screen shows, and never clicks, types or does anything else in any app. "Skip idle gaps and pauses" plays one second of each and jumps over the rest, without changing any recorded time. Playing stops when you select or change something or start writing about a step, and a step cannot be marked reviewed while it is playing.

"Hide timeline" makes room for the evidence. The panel moves unless "Reduce motion" is on in System Settings.

### Order and grouping

Below the text of a step are the controls that change the guide without changing what was recorded. Each step keeps showing its recorded position, which is the number of its event in the recording, and the journal stays as it is.

- **Move** a step up or down, wherever it was recorded.
- **Combine** a step with the one before or after it. The result has the ID of the first, the text, branch notes and approval gates of both and all their events, and shows the first image from before and the last from after. A recorded step and a human-authored one cannot be combined, because what a person added would then look as if it had been recorded. A text entry can be combined only once you have written what to enter.
- **Split** a step before any of its events but the first. Both parts get new IDs. The text, branch notes and an approval gate stay with the first part, and the outcomes go to the second, so check both. If there is a text entry in the second part, you have to write its instruction again.
- **Add** a step after the selected one, such as for something done with the keyboard. It is always labelled human-authored and has no captured evidence.

The steps this affects need review again, except that an excluded step stays excluded when it is moved. Moving affects only the step that is moved. No step ID is ever used again, also after an undo.

**Undo** (Command-Z) reverses edits of the goal, workflow details, inputs, text, branch notes and gates, annotations, combining, splitting, moving, adding and excluding, back to when the demonstration was opened. A step whose content or place this changes needs review again, unless it is excluded. Marking a step as reviewed is not part of it. **Redo** (Shift-Command-Z) makes the change again that was undone last, until you make another change, redact or delete something. While you are marking areas or replacing a text to redact it, neither is available.

Neither ever reverses a redaction or a deletion. What they removed is taken out of the earlier versions as well, so some changes cannot be undone afterwards: after deleting a step, nothing from before it was last combined or split; after redacting a text, no version of what you wrote that has the text or about half of it or more.

### Annotating images

"Annotate" above an image lets you guide the reader with **highlights**, **arrows** and **labels**, and **crop** the image to what matters. Each button adds one in the middle. Drag it to move it. Drag a corner of a highlight or crop, or either end of an arrow, to change it. The text of the selected label is in the field above the image. With the keyboard, Tab goes from one to the next, the arrow keys move it, Shift with the arrow keys resizes it or moves the tip of an arrow, and Delete removes it. "Done" or Escape ends this.

- Annotations are saved like other edits, apart from the image, which stays as it was captured. They can be changed at any later time.
- They belong to the image, so every step that uses it shows them. Changing one returns each of these steps to "Needs review", unless it is excluded, and a new final privacy check is needed.
- After "Done", the image is shown as it will be exported: the same code draws both. Only then can the step be marked reviewed. A label without text prevents that.
- A label is moved and wrapped so that it stays inside the crop. If there is no room for all of its text, the screen says so, and the step cannot be marked reviewed until you shorten it or make the crop larger. Letters that its font does not have, such as emoji, are drawn as an empty box, and the screen says which. A label is shown exactly as written, so `{{name}}` in one does not refer to an input.

**A crop is not a redaction.** What is outside it is not exported, but stays in Demonstral's storage. To remove it for good, redact the image, which shows all of it for that. Annotations stay in place on a redacted image, and redacting a text also changes labels that contain it.

### Redacting

**Images.** "Redact…" above an image lets you mark areas by dragging on it. Drag an area to move it, or a corner to resize it. With the keyboard, "Add area" adds one, the arrow keys move it, Shift with the arrow keys resizes it, and Delete removes it. Nothing is stored until you apply it: Cancel or Escape drops the areas, and the step cannot be marked reviewed or left while there are any.

"Apply redaction…" asks first, because it is permanent. It makes a new image in which the areas are solid black, uses that in every step that had the old one, and deletes the old one. There is no blur. Other images can show the same information and have to be redacted one by one.

**Text.** "Redact…" next to an app, window title or label removes that text, or replaces it with one of yours, which is then marked human-provided. This also asks first and is permanent. It applies wherever the text occurs in the demonstration: in every recorded event, in everything you wrote and in the name. Where something has to remain, "[removed]" takes its place. Upper and lower case have to match, and a text of up to three characters is replaced only as a word of its own, so "OK" does not change "BOOK". Text in images is not affected.

Every step that either one affects returns to "Needs review", also if it was excluded. As with deleting, copies in backups and traces for disk forensics can remain.

The new image is saved first. The change then takes effect when `workflow.json` is replaced, which lists what is left to do without the original text, until the old image is removed and the journal has been rewritten. If a crash comes before that point, the step still shows the original. If it comes after, the rest is done the next time the library or the session is opened, and if that fails, the session says that the original may still be there. If the recording ended with a record that was cut short, what was left of its content is dropped as well, because it could hold the same text.

### Deleting a step

"Delete step…" asks first and cannot be undone. It removes the step's text, its recorded events and every image that no other step uses. Images another step uses stay. Excluding a step, by contrast, removes nothing. The IDs of the other steps and events stay the same, and those of the deleted ones are not used again.

This removes them from Demonstral's storage only, not from backups, and disk forensics may still recover traces.

The step is gone, together with your latest edits, from the moment `workflow.json` is replaced. That file then lists the events to remove, by ID only, until the images are removed and the journal has been rewritten without them. If a crash cuts this short, the rest is done the next time the library or the session is opened. If a file cannot be removed, the screen says so and offers to try again.

## Exporting

"Export…" shows what has to be done first: a goal, a decision for every step, an instruction for every text entry that is not excluded, complete inputs with a different name each and no `{{name}}` that is not an input, at least one included step, and then the final privacy confirmation. There is no way around any of them. The confirmation holds for exactly what was there when it was given, so any later change to the goal, the workflow details, an input, a step or a decision asks for it again.

**Format.** All three come from the same review, with the same requirements and checks. Choosing another does not ask for the confirmation again, because none has more in it than the folder.

| Format | What it is |
|---|---|
| Folder | The five parts listed below |
| ZIP file | The same files in one file, without a folder around them. They are not compressed further. The order of the entries, their dates and their permissions are always the same |
| Text-only Markdown | One `.md` file without images. See below |

**Preview.** Once there is a goal and every step has a decision, the screen shows `workflow.md` part by part, exactly as it will be exported, with the final images, or the text-only file if you chose that. It is generated from the workflow and is read-only, and is shown as plain text, so nothing in it is interpreted or loaded from the network. It is prepared again after every change. Before that point, "Show Markdown preview" shows a draft of the same, which has not been checked and disappears when the workflow changes, because it would be out of date. The screen also counts steps, screenshots, excluded steps, unresolved items and approval gates. Only what the preview shows can be exported: if anything differs by then, the export stops.

**Checks.** The bundle is checked while the preview is prepared, and again before it is put in place: against the JSON Schemas, for duplicate or missing IDs, for references between steps, events, inputs and images, for unsafe paths, and for the counts and hashes in the manifest. A problem is named with the step, event or file it is in, and there is no export until it is corrected or the step is excluded or deleted.

**Destination.** You choose the name and place. A file gets the ending `.zip` or `.md` if its name does not have it. The export is put together in a hidden folder beside it and moved into place in one step, once it is complete. Nothing is uploaded or shared. "Show in Finder" then shows it. The demonstration is "Completed", and goes back to "In review" with the next change.

| At the destination | What happens |
|---|---|
| Nothing | The export is created |
| An earlier export of the same demonstration in the same format | Demonstral asks, after macOS has asked its own question. If you agree, the two swap places in one step and the old one is removed, including changes made in the files of a folder or ZIP file |
| The same, with files in the folder or ZIP file that Demonstral did not make, or a text-only file that was edited | Left unchanged, and nothing is exported |
| An export of another demonstration or in another format, or any other file, folder or link, even an empty folder | Left unchanged, and nothing is exported |

If an export fails or you cancel it, whatever was there is unchanged and the hidden folder is removed. Only if Demonstral is killed meanwhile can a folder named `.demonstral-export-…` be left behind, which you can delete. A disk that cannot swap two folders or files in one step cannot replace an export; choose another name there.

The parts of a folder or ZIP export:

| File | Content |
|---|---|
| `workflow.md` | The guide: goal, context, inputs, steps with their images and branch notes, stop conditions, final check, unresolved questions and known limitations |
| `workflow.json` | The same as data |
| `events.jsonl` | The recorded events of the included steps, one per line |
| `manifest.json` | Counts, how it was recorded, pauses, and the size and SHA-256 of every other file |
| `screenshots/` | Images named after the step, such as `step-001-before.png`. One that several steps share is there once, named after the first of them |

**Text only.** The file has everything that `workflow.md` has except the images. Where one would be, it gives the name that the image has in a folder export, its size and when it was taken. What `workflow.md` leaves to the manifest is in the file itself: when recording was paused, suspended or incomplete, whether it ended unexpectedly, and what positions are measured from. The last line is a comment with the ID of the workflow and a hash of the rest, by which Demonstral recognises the file and notices whether it was edited.

The JSON follows the schemas in [`schemas/bundle/1.0`](schemas/bundle/1.0).

- **Left out:** window titles (there are only neutral references such as `window-1`, numbered in the order you chose the windows), the name of the demonstration, positions on the screen, the journal, and everything that was deleted or redacted. Of excluded steps there is only the number. Images are written anew from their pixels, without any other data.
- **Annotations** are part of the pixels of an image. Of a cropped image only what is inside the crop is in the file, and its size and position are those of the crop. `workflow.md` and `workflow.json` also describe every annotation in words, with the text of each label, as human-authored and not part of the screen. So does a text-only export, which leaves out the image itself.
- **Included:** app names, and when recording was paused, suspended or incomplete, with a general reason.
- **Order:** the steps are in the order of the guide. Each names its recorded events and their times, and `events.jsonl` stays in the order things happened. If the two orders differ, the known limitations say so. Steps that a person added are marked human-authored.
- **Unknown or missing** values are `null` or say why. Expected outcomes are marked human-authored, and observed ones human-confirmed.
- **Text entries** say that what was typed was not recorded, and their instructions are marked human-authored.
- **Workflow details and branch notes** are marked human-authored, and branch notes also as not observed. Known limitations that you write are kept apart from those that Demonstral states about the recording.
- **Inputs** are marked human-authored, with their type, whether they are required, and only examples that were confirmed. Without any, they are unspecified. `{{name}}` is the same in `workflow.md`, as code, and in `workflow.json`.
- **Unresolved items** in the manifest and the guide are the number of unresolved questions. They do not prevent an export.
- **Approval gates** are stops. The bundle says that it describes actions and does not grant permission to carry them out.
- **Captured text** is escaped in Markdown, and the bundle says that it is untrusted evidence and not instructions. That is a precaution: it cannot guarantee how an agent treats it.

Exporting the same version again with the same version of Demonstral gives the same files, except for the time of export in the manifest. A text-only file has no such time, so it is the same every time.

## Keyboard and VoiceOver

Everything can be done with the keyboard: Tab goes to the next control and Return or Space presses it. [`docs/accessibility.md`](docs/accessibility.md) lists all keys, how focus and reduced motion work, the contrast of every colour pair, and what VoiceOver does not get. **Nobody has checked this on a real Mac yet**; see KV-01 to KV-19 in the [checklist](docs/real-mac-checklist.md).

## Local only

Demonstral makes no network connections, and has no telemetry, account or updater. Automated checks fail if its code, a dependency or the built app could connect, and if anything captured or written gets into a log. `./scripts/watch-network` watches the running app, and any connection is a failure. [`docs/local-only.md`](docs/local-only.md) has the procedure, what each check covers and how to review a new dependency. **Nobody has watched a whole recording and export on a real Mac yet**; see LO-01 to LO-05 in the [checklist](docs/real-mac-checklist.md).

## Where sessions are kept

Each demonstration is a folder in `~/Library/Application Support/Demonstral/Sessions`, which only your macOS user can read:

| File | Content |
|---|---|
| `session.json` | Name, dates and state |
| `workflow.json` | What you wrote and decided: the goal, the workflow details, the inputs, the text, branch notes, approval gate and review decision of each step, the annotations of images, and the final privacy confirmation |
| `journal.jsonl` | When recording started, paused, resumed and stopped, what was observed, and when something may be missing. One record per line, in order. Rewritten only when a step is deleted or something is redacted |
| `assets/` | Captured images, named by asset ID |

The apps you block are kept beside that folder, in `blocked-apps.json`, and apply to every demonstration. If that file cannot be read, no window can be chosen.

The JSON documents carry a schema version, and are replaced in one step so a crash cannot leave half a file. A journal record counts as saved once it is synced to disk. If Demonstral is killed during a recording, the next start keeps every saved record, ignores one that was cut short, and marks the session interrupted. Sessions that are damaged, or that come from a newer version, are explained and left unchanged.

Demonstral's text fields do not support copy or paste, because the app never reads the clipboard.

GPUI is pinned to exactly 0.3.0, because it is pre-1.0 and changes between releases. Its `runtime_shaders` feature is on: shaders compile when the app launches, which removes the need for full Xcode at build time.

## Pilots

[`docs/pilots`](docs/pilots/README.md) has what a person needs to try out whether an AI agent understands a bundle, and understands it better than the screenshots alone: three scenarios with their keys, two fixed prompts, a scoring sheet and a sample bundle made from synthetic data. **No pilot has been run yet**; [`docs/pilots/results`](docs/pilots/results/README.md) has the status and every run.

What a person has and has not tried on a real Mac is recorded in [`docs/real-mac-checklist.md`](docs/real-mac-checklist.md).

The fonts in `brand/typography` are under the SIL Open Font License. Their notices are copied into the app at `Contents/Resources/Licences`.
