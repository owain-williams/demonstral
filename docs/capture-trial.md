# macOS capture trial

Which macOS APIs Demonstral will use for capture, what was tried on a real Mac, and what happens when something is missing. Later capture work should follow this document and update it when a check changes a finding.

**Summary**

- Single-window screenshots, window listing and secure-input detection worked on a real Mac.
- **Accessibility and mouse events are not yet verified.** The trial Mac had not granted Accessibility or Input Monitoring, so target lookup, secure-field detection, menu and sheet ownership, and received mouse events have not been seen working.
- Three results need care in later work:
  1. macOS returns an event tap even without permission, but a disabled one. Check `CGEventTapIsEnabled`; do not rely on the tap existing.
  2. ScreenCaptureKit adds sheets and menus to a window's image by default. Always set `includeChildWindows` to false.
  3. Focusing a secure field can open a "Passwords…" popup as a separate window of the same app. Do not capture new windows while a secure field may have focus.

## How to run the probe

The probe is a Cargo example in `crates/platform/examples/probe`. It shares window and accessibility lookups and the screenshot code with the app.

```sh
./scripts/fixture
cargo run -p demonstral-platform --example probe                                    # list fixture windows
cargo run -p demonstral-platform --example probe -- "Fixture Controls" --seconds 60 # observe one
```

It prints permission status, a screenshot size, mouse events in the chosen window, the role and label of each clicked control, and any new fixture window with whether it is tied to the chosen one.

If something covers the chosen window that cannot be tied to it, the screenshot is unavailable, as in the app. Bring the window to the front first.

It only accepts windows of the fixture app. It never asks for a permission, subscribes to keyboard events, or reads the clipboard or field contents. It saves nothing. If a permission is missing, it says so, skips the checks that need it and tries nothing else in their place. It exits with an error if mouse events were unavailable.

**Permissions:** macOS gives them to the app that started the probe, usually your terminal. Add that app under System Settings > Privacy & Security in **Accessibility**, **Screen & System Audio Recording** and **Input Monitoring**, then quit and reopen it. Every command in that terminal then has the same access, so turn the permissions off again after the trial.

The manual steps are CT-01 to CT-15 in the [real-Mac checklist](real-mac-checklist.md#capture-trial).

## APIs chosen

Bindings are the `objc2` family at 0.3.2 (`objc2` itself at 0.6), which GPUI already uses. No separate native bridge is needed. The exact versions are in `Cargo.lock`.

| Capability | API | Binding | Permission |
|---|---|---|---|
| Mouse observation | `CGEventTapCreate`, session tap, listen-only, on its own thread. Mask: left and right down, up and dragged, and scroll | `objc2-core-graphics` | Input Monitoring, checked with `CGPreflightListenEventAccess` |
| Window list and window under the cursor | `CGWindowListCopyWindowInfo`, front to back | `objc2-core-graphics` | None for IDs, owners and bounds; Screen Recording for titles |
| Window screenshot | `SCShareableContent`, then `SCContentFilter(desktopIndependentWindow:)` and `SCScreenshotManager.captureImage`, with `includeChildWindows` false | `objc2-screen-capture-kit` | Screen Recording, checked with `CGPreflightScreenCaptureAccess` |
| Target role, label and bounds | `AXUIElementCopyElementAtPosition` on the selected app only, then `AXRole`, `AXSubrole`, `AXTitle`, `AXDescription`, `AXPosition`, `AXSize` | `objc2-application-services` | Accessibility, checked with `AXIsProcessTrusted` |
| Secure field | `AXSubrole` is `AXSecureTextField`, on the clicked element and on `AXFocusedUIElement` after an `AXFocusedUIElementChanged` notification | `objc2-application-services` | Accessibility |
| System secure input | `IsSecureEventInputEnabled` (Carbon), polled | One `extern "C"` declaration | None |
| Menu, sheet and dialog ownership | Find the new window in the window list, hit-test its centre, follow `AXParent` to an `AXWindow` and compare that with the selected one | `objc2-application-services` | Accessibility |
| Active window | `GetFrontProcess`, then `AXFocusedWindow` | Carbon, `objc2-application-services` | Accessibility for the window |
| Permission revoked | Poll the three checks above. Also treat a disabled tap, a tap-disabled event, an accessibility `APIDisabled` error and ScreenCaptureKit error -3801 as revocation | As above | None |

`AXValue` and `AXSelectedText` hold what a field contains and must never be read. Static text usually keeps its wording in `AXValue`, so it will have no label.

There is no public call from a window ID to its accessibility element. Demonstral and the probe match windows by exact frame and require exactly one match. The private `_AXUIElementGetWindow` is not used.

Setup asks for a permission with `CGRequestScreenCaptureAccess`, `AXIsProcessTrustedWithOptions` or `CGRequestListenEventAccess`, only when the user presses Open Settings, and then opens an `x-apple.systempreferences:` page. Apple does not document those page addresses. Neither step has been run on a real Mac yet (RS-02).

## Findings

"Real Mac" means the call ran against live macOS, not a mock. Every such run was on **macOS 26.2 (25C56), Mac mini `Macmini9,1` with Apple M1, one 2560x1440 display at scale 1, on 2026-12-28**. A coding agent did the runs, so they do not complete any checklist item. The terminal had Screen Recording, but not Accessibility or Input Monitoring.

Runs marked † used a temporary copy of the fixture that pressed its own buttons on a timer, and a throwaway Swift program that saved images for inspection. Neither is in the repository.

| # | Finding | Status |
|---|---|---|
| 1 | The three permission checks return a status without showing a prompt | Real Mac |
| 2 | Without Input Monitoring or Accessibility, a mouse-only listen tap is created but stays disabled, even after `CGEventTapEnable` | Real Mac |
| 3 | With Input Monitoring, the tap is enabled and delivers clicks, drags and scrolls. Whether Accessibility alone is enough is also unknown | Not yet verified |
| 4 | A 540x612 point window gives a 540x612 pixel image at scale 1. Single captures took 95 to 103 ms | Real Mac |
| 5 | By default the image of a window includes its open sheet or menu. Capturing the sheet or menu by its own ID then returns a shrunken image of the parent, with plausible dimensions | Real Mac † |
| 6 | With `includeChildWindows` false, the parent, sheet, menu and popup are each captured alone and correctly | Real Mac † |
| 7 | A filter made with `initWithDisplay:includingWindows:` for the parent and one child shows exactly those two, in place. This suits evidence of a tied menu or sheet | Real Mac † |
| 8 | `includeChildWindows` needs macOS 14.2 according to Apple's SDK header. Behaviour on 14.0 and 14.1 is unknown | Not yet verified |
| 9 | Menus and the secure-field popup appear in the window list at layer 101. Sheets, dialogs and unrelated windows are all at layer 0, so the list alone cannot tell them apart | Real Mac † |
| 10 | Focusing the fixture's secure field opens a "Passwords…" popup window owned by the fixture | Real Mac † |
| 11 | `IsSecureEventInputEnabled` reports secure input turned on and off by another process | Real Mac, using a small program that turned it on for two seconds |
| 12 | A focused secure field in the fixture turns system secure input on. It did not in the trial, but the fixture was not the active app | Not yet verified |
| 13 | Hit-testing returns role, label and bounds, and nothing for the unlabelled control | Not yet verified |
| 14 | Secure fields are recognised by subrole, on click and on focus | Not yet verified |
| 15 | Following parents links a menu, context menu or sheet to its window, and does not link an unowned dialog | Not yet verified |
| 16 | Without Accessibility, new windows are reported as "ownership undetermined" and not captured | Real Mac † |
| 17 | Revoking each permission while running is noticed, and does not disturb system input. The Screen Recording check may keep returning its old answer until restart, which is why the probe also stops on error -3801 at its next screenshot, on `APIDisabled` and on a disabled tap | Not yet verified |
| 18 | At scale 2, a 540x612 point window gives a 1080x1224 pixel image with the origin from the window list. Taking one took 109 to 123 ms | Real Mac, main display only, now at 3840x2160 shown as 1920x1080 |
| 19 | Two screenshots of an unchanged window half a second apart are identical, and two of Fixture Motion are not | Real Mac, using a small program that is not in the repository |
| 20 | Scale and position are right on displays with negative origins | Not yet verified |
| 21 | Four fixture windows captured one by one from a single request, while another app's window covered them all, took 146 ms at scale 2. Put together, each had its expected size, and the number of blank pixels was the uncovered area plus the rounded corners. No menu or sheet was open | Real Mac, using a temporary test that is not in the repository |

## The guard during a recording

`Guard` in `crates/platform/src/guard.rs` applies the choices above to a running recording. It checks permissions, whether the window exists, the active window, focus and secure input, with a pause of 100 ms between checks. `crates/policy/src/surroundings.rs` decides which results suspend. **No run with Accessibility granted has been made, so none of this is verified on a real Mac**; see AS-01 to AS-15 in the checklist.

- **It polls.** A change is noticed at the next check, so later capture code must not rely on the last result alone: check again before accepting an interaction or image.
- **The active app** comes from `GetFrontProcess`, which Apple has deprecated. `NSWorkspace.frontmostApplication` cannot replace it here: on macOS 26.2, asked on a background thread as the guard does, it kept giving the first app through six switches, so a recording stays suspended with "Another window is active". The ignored test `the_active_app_is_followed_from_a_background_thread` switches between real apps to check this.
- **A slow app:** Demonstral waits at most 0.25 seconds for each accessibility reply. If no check finishes for a second, recording suspends and needs an explicit Resume.
- **Menus, sheets and popups:** the guard looks for an open menu of any app, or any window at least 40 points wide and high that overlaps the selected one from in front. The owner does not matter, because a system dialog can appear without its app becoming active. Only Demonstral's own windows, the Dock and the menu bar are ignored. Each one found must be tied to the window as described below, or recording suspends. A browser's suggestion list or find bar, a notification, or a tool that floats above other windows may therefore suspend too.
- **Secure fields without accessibility data:** an app that cannot report which control has focus cannot be recorded: the check counts as failed, so recording suspends and Resume is refused. If the app reports a control but not that it is secure, only system secure input can reveal a password field.
- **Screen Recording:** the permission check may lag behind (17), so error -3801 from a screenshot suspends too.
- **A closed window** that macOS keeps in its window list is recognised by its accessibility element having become invalid. The element is looked up from the first check on, even while another app is active. If the window closes before it could be identified, the guard looks for its frame among the windows the app still reports; a window on another desktop may be missing there and be called closed until it is back on screen.
- **Panels of other apps** that take the keyboard without becoming the active app, such as Spotlight, are noticed only if they overlap the selected window, are at the menu level or turn on secure input.

## Menus, sheets and dialogs during a recording

`crates/platform/src/guard/tie.rs` decides what is tied to the selected window. **Tested only with a stand-in for macOS**; see MS-01 to MS-16 in the checklist. A window in front is tied only if all of this holds:

1. The window list says that it belongs to the selected app's process.
2. Lookups at places at most 40 points apart all over it, where nothing covers it, each find an element of that same process. At least half of the places must be uncovered, and all lookups together may take 0.3 seconds. Something smaller than 40 points could be missed. Going down the accessibility tree instead is ruled out. Once another process was seen in a window, that window is not tied again, because a menu could hide the prompt later. This rules out security prompts, which other processes show, also inside a sheet. It rules out other remote content too, such as Open and Save panels and web pages in a sheet.
3. Following `AXParent` from the most central one passes an `AXMenu`, `AXSheet` or `AXWindow` and ends at the selected window.
4. That element's frame matches the window's within 10 points on each side. This is a guess at the margin of a menu; if it is too small, menus suspend.

- **Menus of the menu bar** have no window among their parents, so they suspend.
- **Opening:** the window list can show something before Accessibility does, or while it still moves. If the only doubt is about the selected app's own windows, the guard looks again for up to 0.25 seconds before it suspends. Screenshots and clicks are refused in that time.
- **A press that opens a menu:** the menu can be there before the lookup. The event's window field tells what was pressed, and then the control above the menu is described. Without that field, a press where the menu and its control overlap is marked incomplete.
- **Closed before the lookup:** if the event names a window that has gone from the screen, or a sheet that has moved away, and the selected app is active, the click is marked incomplete. Without the window field this cannot be told, and the click could be taken for one on what was behind the menu.
- **Images:** each window is captured alone and put together in memory, at its place on screen. No area of the screen is ever captured, so another window cannot appear, and gaps are transparent. The list of windows must be the same before and after. This was chosen over the display filter (7), which works on one display only.

## Clicks during a recording

`Observer` in `crates/platform/src/mouse.rs` owns the event tap, and `crates/platform/src/guard/look.rs` looks up the control. **No run with Accessibility or Input Monitoring granted has been made, so none of this is verified on a real Mac**; see CL-01 to CL-12 and GS-01 to GS-13 in the checklist. The only real run was an automated test on the trial Mac without those permissions: macOS made a disabled tap, the observer reported that it does not work, and no tap was left after it was dropped.

- **Mask:** left and right button down, up and dragged, and scroll. Not `mouseMoved`, no other button and no keyboard event. Whether Control is held is read from the flags of a mouse press, because macOS then treats it as a right-click.
- **Double-clicks:** the event's click count decides, which follows the user's speed setting, together with the window field: two presses in different windows, such as a control and the menu it opened, never join. A click stays open for `NSEvent.doubleClickInterval` before it is saved.
- **Drags:** followed in points of the screen from 4 points on, passed on at most every 25 ms, and simplified as they arrive. Only points in the frame that the window, or the menu or sheet pressed, had at the press are kept.
- **Scrolls:** `kCGScrollWheelEventPointDeltaAxis1` and `Axis2`, added up in the callback and passed on at most every 25 ms, or up to 100 ms later at the end. Their sign is taken to be positive towards the top and left of the content, whatever the user's scroll direction. **This, whether a mouse wheel fills them in, and whether the window field is set on scroll events are not verified on a real Mac**; see GS-05. A scroll is looked up once, at its start.
- **Threads:** the callback copies the time, position and receiving window into a queue of 256 and returns. A second thread does the lookups. Saving is done elsewhere again.
- **Late results:** each press carries the time it happened. It counts only if the current stretch of recording had begun by then, and is checked again when the button is released. If recording paused or stopped first, the target is dropped and only the time of the press is kept, as incomplete.
- **Overflow:** a release carries the time of its press and is never paired with another one. If either half of a click is dropped, the time marked as incomplete starts at the press.
- **Which window:** the event's field for the window that receives it (`kCGMouseEventWindowUnderMousePointerThatCanHandleThisEvent`) decides, if it is filled in. Whether a session tap gets it is unknown. If not, the window list and the process that owns the frontmost element at that point must both agree on the selected window. That is the only use of the system-wide accessibility element, and only its process ID is read.
- **What is read:** role, subrole, title, description, position and size of the control, and role and subrole of the elements above it, up to the window. Any secure one among them counts.
- **Areas are not controls:** a window, a web page, or an unlabelled group or scroll area means that the control itself is unknown, so the fallback applies.
- **A disabled tap** counts as a lost permission, so recording suspends. The observer keeps trying to make a new one, and Resume works once it has.

## Focus during a recording

`crates/platform/src/guard/focus.rs` looks at which control has the keyboard focus, and `crates/app/src/focus.rs` decides when. **Tested only with a stand-in for macOS**; see TE-01 to TE-13 in the checklist.

- **How:** it asks the selected app for `AXFocusedUIElement` with a pause of 100 ms between looks, on a guard of its own, so that a slow answer does not hold up the safety checks. A notification is not used, because it could arrive after a pause.
- **What is read:** the same as for a click: role, subrole, title, description, position and size of that control, and role and subrole of the elements above it. Never `AXValue`, nor whether it can be set, selected text, a placeholder or a character count.
- **Text fields** are recognised by role: `AXTextField`, `AXTextArea`, `AXComboBox`, `AXDateField`, `AXDateTimeArea` and `AXTimeField`. A read-only text area is among them. An editable web element with another role is not.
- **Secure fields:** checked before anything else is asked, and the guard's checks are repeated before anything is kept.
- **One visit:** it lasts while macOS reports the same element. An app that makes a new element for the same field would give a second step. Whether any does is unknown.
- **Clicks:** focus that moves during a press, or within 500 ms of its release, counts as caused by the click. The 500 ms are an assumption.

## The shortcuts during a recording

`Shortcut` in `crates/platform/src/shortcut.rs` uses `RegisterEventHotKey` from Carbon's Event Manager, declared by hand because the bindings in use do not have it. It registers Control-Option-Command-P for pausing and Control-Option-Command-R for the panel. macOS calls back only for these, so this observes no other key, uses no event tap and needs no permission.

- **Exclusive:** it is registered with `kEventHotKeyExclusive`. Otherwise registering would succeed even if another app had taken the combination for itself, and pausing would silently do nothing.
- **Real Mac:** a small program that is not in the repository registered it, was refused a second time in the same process and in another one, received a hot key event that it sent to itself, and could register again after releasing it. **Nobody has pressed the keys yet**; see CK-07 to CK-13 in the checklist.
- **The panel:** Control-Option-Command-R makes the panel the key window without activating Demonstral, so the recorded app should stay active. To give the keyboard back, `crates/platform/src/panel.rs` takes the panel off the screen and puts it back at once, because macOS has no call for it. **Tested only with a stand-in for macOS**; see KV-02 to KV-07.

## Screenshots during a recording

`Camera` in `crates/platform/src/screenshot.rs` takes them, `crates/app/src/sampling.rs` decides when, and `crates/engine/src/frames.rs` decides which are evidence. The camera ran on a real Mac through the probe (18, 19). **A whole recording with screenshots has not**, because that needs Accessibility and Input Monitoring; see SS-01 to SS-10 in the checklist.

- **Position:** the frames of the window and of what is tied to it are read before and after each screenshot. The window's own corner is stored beside the image's, because targets are relative to the window. If it changed, or its size is not what ScreenCaptureKit reports, there is no image.
- **Time:** the time at which macOS took the image within the call is not known, so both ends are stored. Each rule uses the end that could break it.
- **Presses:** a press counts from the time in the event, if that is plausible, not from when it was delivered. The header says only "roughly, nanoseconds since startup".
- **Presses not looked up yet:** no click is given its image from after while one is waiting, and only 250 ms after the image was taken.
- **Safety:** the guard's checks are repeated after each screenshot, before it is kept.
- **Late replies:** after 1 second the screenshot counts as failed, and is dropped if it still comes.

## Sandboxing

**Decision: do not sandbox Demonstral.** `packaging/Info.plist` and signing need no change, because the app has no sandbox entitlement today.

- **Real Mac:** the probe, signed ad hoc with `com.apple.security.app-sandbox`, could still list windows, take a window screenshot and detect secure input. It ran from a terminal that had Screen Recording. Its event tap was disabled, as it was outside the sandbox.
- **Not yet verified:** accessibility lookup from the sandbox, because Accessibility was not granted either way. A web search summary of Apple Developer Forums threads, such as [707680](https://developer.apple.com/forums/thread/707680), says Apple's support engineers advise that sandboxed apps cannot use Accessibility on other apps, while listen-only taps are allowed. The threads themselves could not be opened to confirm this.

Target labels, secure-field detection and ownership all depend on Accessibility, so the decision rests on that reported restriction. Being unsandboxed rules out the Mac App Store, which is already out of scope. It also means macOS does not confine the app's file or network access, so the local-only rules must be enforced and tested in Demonstral itself. If CT-12 shows that Accessibility works in the sandbox, reconsider.

To run CT-12, first grant your terminal the permissions, then:

```sh
cargo build -p demonstral-platform --example probe
app="$(mktemp -d)/Probe.app" && mkdir -p "$app/Contents/MacOS"
cp target/debug/examples/probe "$app/Contents/MacOS/"
plutil -create xml1 "$app/Contents/Info.plist"
plutil -insert CFBundleExecutable -string probe "$app/Contents/Info.plist"
plutil -insert CFBundleIdentifier -string io.github.owain-williams.demonstral.probe "$app/Contents/Info.plist"
plutil -create xml1 "$app/../sandbox.plist"
plutil -insert 'com\.apple\.security\.app-sandbox' -bool true "$app/../sandbox.plist"
codesign --force --sign - --entitlements "$app/../sandbox.plist" "$app"
"$app/Contents/MacOS/probe" "Fixture Controls"
```

## When something fails

No fallback captures more than the user selected, or switches to another API.

| Situation | What Demonstral must do |
|---|---|
| A permission is missing before Start | Keep Start disabled and name the permission |
| The tap is not created, or is created but disabled (2, 3) | Keep Start disabled; suspend if already recording |
| macOS disables the tap, or the event queue overflows | Mark the interval incomplete; suspend if the tap stays off |
| Mouse events need a permission other than Input Monitoring (3) | Require the permission that is needed; do not record without mouse events |
| A screenshot fails or times out | Mark that image unavailable, with the reason |
| `includeChildWindows` is missing, on macOS 14.0 and 14.1 (8) | Mark images unavailable |
| Hit-testing finds no labelled control (13) | Store window-relative coordinates as fallback evidence and flag "secure-field check unavailable" |
| Accessibility as a whole is unavailable, so secure fields cannot be checked (14) | Suspend; take no screenshot |
| Secure field focused, or system secure input on (10, 12) | Suspend; discard the interaction and capture no popup |
| Ownership of a new window is unknown, or two windows share a frame (15) | Suspend; capture nothing from it |
| A menu, sheet or dialog cannot be tied to its window (15) | Treat it as unknown ownership: suspend |
| A revocation check is slow or returns an old answer (17) | Suspend on the first API error, and require an explicit Resume |
| Scale or display position is wrong (18, 20) | Mark the highlight or image unavailable on that display |
