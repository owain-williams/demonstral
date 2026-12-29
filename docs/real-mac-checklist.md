# Real-Mac checklist

What a person has tried on a real Mac, using the locally signed app. Automated tests, CI and checks run by a coding agent do not count here.

**Result** is `pass`, `fail` or `not yet verified`. Set it to `pass` or `fail` only after trying the item yourself, and fill in every column:

- **macOS:** `sw_vers -productVersion`
- **Machine:** model and chip, such as "MacBook Air, M2"
- **Build:** the commit (`git rev-parse --short HEAD`) and signing identity, such as "1a2b3c4, ad-hoc"
- **Date:** YYYY-MM-DD

If a later change affects an item, set it back to `not yet verified`. Describe failures under Notes. Each feature adds its own items when it lands.

## Status

**The run has not been started: none of the 262 items has been tried by a person.** The MVP is not complete until every item is `pass` and the [pilots](pilots/README.md) are done. An item that fails or cannot be tried keeps the list open.

### Tested coverage

Only what a person tested counts. Move a line to "tested" when the items that need it have a result, and keep everything else listed as untested.

| | Tested by a person | Untested |
|---|---|---|
| macOS | None | 14, 15 and 26, all releases |
| Mac | None | Every model and chip |
| Display | None | Scale 1, Retina (scale 2), two displays of different scales, a display with a negative origin (left of or above the main one) |
| Browser | None | Safari, Chrome and every other |
| Other apps | None | Every app, including those built with Electron |

## How to do the run

A coding agent cannot do any of this: it needs a person at the Mac who grants permissions and looks at the screen.

### What you need

| For | Items |
|---|---|
| A second display, placed left of or above the main one in System Settings > Displays | RS-07, CL-09, GS-08, SS-09, MS-07, MS-13, RV-04, CT-14 |
| Both a Retina display and one at scale 1. A 4K display set to "looks like 1920 x 1080" is at scale 2 | RS-07, CL-09, GS-08, SS-09, MS-07, MS-13, RV-03, RV-16, RV-28, EX-27, CT-13 |
| A Mac with macOS 14 | SH-09, CT-15 |
| A trackpad and a mouse with a wheel | GS-05, GS-06, RV-16, RV-28, EX-10 |
| A browser with [`fixture/page.html`](../fixture/page.html), the "local test page" | AS-12, CL-03, TE-11, MS-11 |
| An app built with Electron | AS-15, CL-10, TE-12 |
| Another app that registers global shortcuts | CK-12, KV-06 |
| An external disk formatted as exFAT, and a network folder | EX-08 |

### Order

1. **Fix the build.** Commit everything, check that `./scripts/check` passes, run `./scripts/bundle`, and note `git rev-parse --short HEAD`. Sign with a certificate if you can (see [Signing](../README.md#signing)): after an ad-hoc rebuild, macOS may ask for the permissions again.
2. **Start with what decides whether recording works at all:** FX, then CT-01 to CT-11, then RS-01 to RS-08. If one of these fails, stop and get it fixed, because most later items depend on it.
3. **Try the core once:** RP-01, RP-04, RP-05, RP-06, AS-01, AS-05, CL-01, CL-03, SS-01, RV-03 and EX-04. A failure here blocks the release.
4. **Do the rest by section,** on one display first. Then connect the second display and do all items of the first two lines above together.
5. **Finish with** permission revocation (AS-07, CL-11, CK-10), force-quit (RP-08, RV-15, RV-19, RV-39) and network monitoring (LO).

If you want to keep demonstrations that are already in the library, copy `~/Library/Application Support/Demonstral` first. Items such as LB-06, RP-09 and RV-10 change files there. SH-01 needs an empty library.

### When something fails

1. Set the item to `fail`, fill in every column, and describe under [Notes](#notes) what you did, what you expected and what happened. Use made-up content only.
2. After the fix, `./scripts/check` has to pass on the new commit. Build again and repeat the item yourself. Set it to `pass` with the new build and date, and keep the note.
3. Set every other item that the fix could affect back to `not yet verified`.

When all items of a capability are `pass`, move it to the verified part of the status in [`PRODUCT.md`](../PRODUCT.md#status). Move it back if one of them no longer is.

### See what is left

```sh
grep -E '^\| [A-Z]{2}-[0-9]+ ' docs/real-mac-checklist.md | awk -F' [|] ' '{ print $3 }' | sort | uniq -c
```

## App shell

Build with `./scripts/bundle`, then open `target/release/Demonstral.app` from Finder.

| ID | Item | Result | macOS | Machine | Build | Date |
|---|---|---|---|---|---|---|
| SH-01 | The app opens to the library and shows "No demonstrations yet" | not yet verified | | | | |
| SH-02 | Finder and the Dock show the Demonstral icon | not yet verified | | | | |
| SH-03 | The logo is sharp, and headings use Space Grotesk and body text Inter | not yet verified | | | | |
| SH-04 | Switching between light and dark in System Settings while the app is open updates it at once | not yet verified | | | | |
| SH-05 | At the smallest window size, text wraps and the content scrolls | not yet verified | | | | |
| SH-06 | Command-Q quits, and so does closing the window | not yet verified | | | | |
| SH-07 | macOS asks for no permissions when the app is opened and used, until Open Settings is pressed | not yet verified | | | | |
| SH-08 | VoiceOver reads the logo, headings and text in order | not yet verified | | | | |
| SH-09 | The app opens on macOS 14, the declared minimum | not yet verified | | | | |

## Library and sessions

Sessions are kept in `~/Library/Application Support/Demonstral/Sessions`.

| ID | Item | Result | macOS | Machine | Build | Date |
|---|---|---|---|---|---|---|
| LB-01 | New demonstration needs a name but not a goal, and the draft is still listed after quitting and reopening | not yet verified | | | | |
| LB-02 | The most recently changed demonstration is first, with the right name, local time, state and size | not yet verified | | | | |
| LB-03 | Delete asks first; Return and Escape do not delete; confirming removes the session's folder | not yet verified | | | | |
| LB-04 | Everything works using only the keyboard, with visible focus: Tab, Shift-Tab, Return, Space, Escape and Command-N | not yet verified | | | | |
| LB-05 | Text fields accept accents, emoji, dictation and an input method such as Japanese, and long text scrolls | not yet verified | | | | |
| LB-06 | After putting `{` in one session's `session.json`, that session is explained and the others still open | not yet verified | | | | |
| LB-07 | VoiceOver reads the list, buttons, text fields and the delete prompt | not yet verified | | | | |

## Recording setup

Open a draft in the library. Start the fixture with `./scripts/fixture`. To repeat the permission items from the start, run `tccutil reset All io.github.owain-williams.demonstral`, which removes only Demonstral's permissions.

| ID | Item | Result | macOS | Machine | Build | Date |
|---|---|---|---|---|---|---|
| RS-01 | With all three permissions off, opening a draft names each as "Not allowed" with a reason, lists each under "Before you can start", and Start recording is unavailable. Opening the draft shows no macOS prompt | not yet verified | | | | |
| RS-02 | Open Settings for each permission opens that permission's page in System Settings, and Demonstral is in its list. Note any prompt macOS shows first | not yet verified | | | | |
| RS-03 | Turning on Accessibility changes it to "Allowed" within about a second, without reopening the app | not yet verified | | | | |
| RS-04 | Turning on Screen Recording and Input Monitoring changes each to "Allowed", at once or after following the quit and reopen instruction. Note which needed it | not yet verified | | | | |
| RS-05 | With all three on, open windows are listed by app and title with no thumbnail, and there is no choice of a whole app or display. Demonstral's own window is not listed | not yet verified | | | | |
| RS-06 | Choosing a Fixture window outlines exactly that window. The outline follows it when moved, lets clicks through, and goes when the window is minimised or closed, or on Back to library | not yet verified | | | | |
| RS-07 | The outline is in the right place on a Retina display, and on a display left of or above the main one | not yet verified | | | | |
| RS-08 | With all three on and a window chosen, the state is "Ready to record". Turning a permission off returns it to "Draft" and names the permission | not yet verified | | | | |
| RS-09 | Passwords, Keychain Access and any other installed password manager are never offered while open, and are named as excluded. Note which ones were tried | not yet verified | | | | |
| RS-10 | Block app removes that app's windows from the list, still does after quitting and reopening, and Unblock brings them back | not yet verified | | | | |
| RS-11 | The macOS screen recording indicator never appears while this screen is open | not yet verified | | | | |
| RS-12 | Everything works using only the keyboard, with visible focus, and VoiceOver reads permission status, windows, which windows are selected and why Start is unavailable | not yet verified | | | | |

## Recorder panel and lifecycle

Open a draft, choose a Fixture window, press Start recording and click in that window. The recording is "Suspended" until you do, because Demonstral's own window is active. Steps counts the clicks, focus changes and text entries that are saved. A session's `journal.jsonl` shows what was kept.

| ID | Item | Result | macOS | Machine | Build | Date |
|---|---|---|---|---|---|---|
| RP-01 | Start opens the panel at the top right, and it says "Recording" once the chosen window is active, with the chosen app and window title, elapsed time, active time, steps, Pause, Stop and Checkpoint. Nothing pulses or blinks | not yet verified | | | | |
| RP-02 | The panel stays above other apps while they are active, on other desktops and over a full-screen app, and can be moved by its title bar | not yet verified | | | | |
| RP-03 | Pressing Pause, Resume or Stop in the panel while another app is active works on the first click and does not bring Demonstral's main window forward | not yet verified | | | | |
| RP-04 | With the chosen window active, Pause in the panel changes the state to "Paused" at once. Active time stops, elapsed time goes on, and both go on after Resume | not yet verified | | | | |
| RP-05 | After pausing, typing a made-up secret in the fixture's Note field and resuming, the session folder has one "paused" and one "resumed" record for that time and nothing of the secret | not yet verified | | | | |
| RP-06 | Stop closes the panel, and the main window shows the session "In review" | not yet verified | | | | |
| RP-07 | Closing the panel with its close button, closing the main window, and Command-Q each stop the recording. After reopening if needed, the session is "In review", not "Interrupted". Try it while recording and while paused | not yet verified | | | | |
| RP-08 | After a force-quit during a recording, the session is "Interrupted", opens, and offers no way to continue. Recording does not start by itself | not yet verified | | | | |
| RP-09 | After `chmod 500` on the session's folder during a recording, pressing Pause ends it: the panel says it stopped and why, and the session opens as "Interrupted". Undo with `chmod 700` | not yet verified | | | | |
| RP-10 | The panel is readable in light and dark, and follows a change while it is open | not yet verified | | | | |
| RP-11 | Pause, Resume and Stop work using only the keyboard in the main window, with visible focus, and VoiceOver reads the state, times and buttons there and in the panel | not yet verified | | | | |

## Automatic suspension

Start the fixture with `./scripts/fixture`, choose Fixture Controls and start recording as above. "Suspends" means that the panel says "Suspended" with a reason within about half a second. Afterwards, check that `journal.jsonl` has a "paused" and a "resumed" or "stopped" record for each time, and no name, title or text from any window.

| ID | Item | Result | macOS | Machine | Build | Date |
|---|---|---|---|---|---|---|
| AS-01 | Clicking another app's window suspends, and so does another Fixture window that was not chosen. Clicking back in Fixture Controls resumes without pressing anything, and the panel shows both changes | not yet verified | | | | |
| AS-02 | Recording stays on while Fixture Controls is used normally: moving and resizing it, clicking its buttons, typing in Note, and hovering | not yet verified | | | | |
| AS-03 | A menu in the menu bar suspends while open and recording resumes when it is closed. The Colour menu, the Click pad context menu and the sheet do not suspend (MS-01) | not yet verified | | | | |
| AS-04 | "Open dialog" and "Open unrelated window" suspend until Fixture Controls is active again. Note what happens while the new window still overlaps it | not yet verified | | | | |
| AS-05 | Clicking Passcode, or reaching it with Tab, suspends and names a password field or secure keyboard entry. Resume is refused with the reason while it has focus. "Leave text field" does not resume; pressing Resume then does | not yet verified | | | | |
| AS-06 | With Secure Keyboard Entry turned on in Terminal's menu, recording suspends when Terminal becomes active. Returning does not resume, and Resume works once secure entry is off | not yet verified | | | | |
| AS-07 | Turning off Accessibility, Input Monitoring and Screen Recording, in separate runs, each suspends with a reason. Resume is refused until it is on again, and then needs a press. Note any that macOS reports late, or that quits Demonstral | not yet verified | | | | |
| AS-08 | Closing Fixture Controls suspends and says that the window has closed. With no other window chosen, Resume is refused, and Stop saves the recording. Repeat by closing it straight after Start, before clicking in it, and by quitting the fixture | not yet verified | | | | |
| AS-09 | Minimising Fixture Controls, hiding the fixture and switching desktop each suspend, and going back resumes. None says that the window has closed | not yet verified | | | | |
| AS-10 | After Pause in the panel, switching to another app and back leaves it "Paused". Pressing Pause while suspended by another window does the same | not yet verified | | | | |
| AS-11 | Clicking the panel's buttons does not itself suspend the recording. Resume in Demonstral's main window waits, and recording resumes on returning to the chosen window | not yet verified | | | | |
| AS-12 | AS-01, AS-02 and AS-05 give the same results with a browser window, using a password field on the local test page. Note any popup, find bar or suggestion list that suspends | not yet verified | | | | |
| AS-13 | All text fits in the panel for each reason, and VoiceOver reads the state and the reason | not yet verified | | | | |
| AS-14 | Opening a menu bar extra such as Wi-Fi or Control Centre over Fixture Controls, a system dialog in front of it, and a notification on it each suspend, and recording resumes when they are gone. The recorder panel, the Dock and the menu bar do not suspend, also when the panel is over the window | not yet verified | | | | |
| AS-15 | Try several ordinary apps, including a browser and one built with Electron. Note any that always suspends because it cannot report focus, or because a tool floats above it | not yet verified | | | | |

## Several windows and apps

Start the fixture with `./scripts/fixture` and open a browser window with a public page. Choose the windows that the item names and start recording. Click once in the first of them so that recording begins.

| ID | Item | Result | macOS | Machine | Build | Date |
|---|---|---|---|---|---|---|
| MW-01 | Fixture Controls, Fixture Canvas and a browser window can all be chosen. Each is listed by app and title, outlined at once and shows the number it was chosen as. Choosing one again removes its outline and renumbers the rest | not yet verified | | | | |
| MW-02 | Closing one of the chosen windows before Start drops it with a notice, and the others stay chosen. Start never begins with fewer windows than were shown | not yet verified | | | | |
| MW-03 | Recording two Fixture windows and the browser window, moving between them by click, Command-Tab, Command-` and the Dock keeps the state "Recording". Note any brief suspension. The panel shows the window in use within about half a second | not yet verified | | | | |
| MW-04 | Each of those moves gives exactly one "window change" step, before the click that caused it if there was one. Going back and forth quickly gives no false or missing step without a mark | not yet verified | | | | |
| MW-05 | For a click that brings another chosen window to the front, the image from before is unavailable. No image from before shows the window used earlier. A second click a few seconds later has one of the right window | not yet verified | | | | |
| MW-06 | With two chosen windows overlapping, no image of one shows the other. Scrolling a chosen window in the background is marked as something missed and does not suspend | not yet verified | | | | |
| MW-07 | Activating a window of an app that was not chosen suspends, with no "Add this window". Going to any chosen window resumes, also another than before. `journal.jsonl` has only the times and the kind of reason, and no app name or title | not yet verified | | | | |
| MW-08 | "Open unrelated window" suspends and the panel offers "Add this window" while that window is active, and still does while Demonstral itself is active. It does the same for a new window opened after minimising the chosen window of that app, and after closing it and pressing Resume while another app's chosen window is left. All text and buttons fit in the panel | not yet verified | | | | |
| MW-09 | Before pressing it, clicks in the new window add no step, and nothing of it is in `journal.jsonl` or `assets`. Pressing it adds one "scope change" step, and recording goes on once the window is active. Clicks in it are then steps with images of that window | not yet verified | | | | |
| MW-10 | With the browser chosen and recording, opening a password manager in front suspends, and none of its windows is ever offered or added | not yet verified | | | | |
| MW-11 | Closing the chosen window in use suspends and says that it has closed. Going to another chosen window does not resume; pressing Resume then does. Repeat ten times with two chosen windows of the same app side by side, where closing one activates the other: it never just goes on recording. Closing a chosen window that is not in use changes nothing | not yet verified | | | | |
| MW-12 | In Review, window changes and scope changes are in the step list in order, with app, window title and number, and say why there is no image. After export, `events.jsonl` and `workflow.md` name the windows only as `window-1` and so on | not yet verified | | | | |

## Clicks

Start the fixture with `./scripts/fixture`, choose Fixture Controls unless the item says otherwise, start recording and click once in the window's background so that recording begins. That click does not count. Focus changes and text entries add steps of their own (TE-01 to TE-05); leave them out when counting here.

| ID | Item | Result | macOS | Machine | Build | Date |
|---|---|---|---|---|---|---|
| CL-01 | Clicking Approve in Fixture Controls raises Steps by one within about 2.5 seconds. After Stop there is one step, "Click “Approve” (button)", with the right time, app, window title and bounds | not yet verified | | | | |
| CL-02 | Clicking the "Mystery" box gives one step with a point in the window, marked as fallback evidence and "Secure-field check unavailable", with no role or label | not yet verified | | | | |
| CL-03 | Clicking Passcode suspends and adds no step. `journal.jsonl` has a gap and neither "Passcode" nor coordinates. Repeat with a password field on a local web page | not yet verified | | | | |
| CL-04 | Clicks in another Fixture window, another app, the Dock where it overlaps Fixture Controls, and the menu bar add no step | not yet verified | | | | |
| CL-05 | Moving the recorder panel over Fixture Controls and clicking or dragging it, including its buttons, adds no step | not yet verified | | | | |
| CL-06 | Clicks in Fixture Controls while paused add no step, and neither does the click that returns to it from another app | not yet verified | | | | |
| CL-07 | Clicking with the middle button, and moving the pointer, add no step. Double-clicks, right-clicks, scrolls and drags are under GS | not yet verified | | | | |
| CL-08 | Ten quick clicks on Approve add steps in order that make ten clicks together: macOS counts the first two as a double-click, so there are nine. The mouse stays smooth. Note any "Recording incomplete" message | not yet verified | | | | |
| CL-09 | With the window on a display left of or above the main one, and on a Retina display, points and bounds within the window are right | not yet verified | | | | |
| CL-10 | Clicking links and buttons in a browser and in an Electron app gives the right role and label, or the fallback. Note any that is left out or marked incomplete | not yet verified | | | | |
| CL-11 | Turning off Input Monitoring during a recording suspends it. After turning it on again and pressing Resume, clicks are recorded. Note whether Demonstral has to be reopened | not yet verified | | | | |
| CL-12 | The step list is readable in light and dark, and VoiceOver reads each step with its details | not yet verified | | | | |

## Double-clicks, right-clicks, scrolls and drags

Record as under Clicks, in the fixture window that the item names, and wait 3 seconds after each gesture unless the item says otherwise.

| ID | Item | Result | macOS | Machine | Build | Date |
|---|---|---|---|---|---|---|
| GS-01 | Double-clicking the Click pad gives one step, “Double-click …”, and no click. It shows the pad from before the first click and after the second | not yet verified | | | | |
| GS-02 | With the double-click speed in System Settings at its slowest, two slow clicks that the Click pad shows as a double-click still give one step, and a single click is saved a little later | not yet verified | | | | |
| GS-03 | Double-clicking a word in Note gives one double-click and one text entry | not yet verified | | | | |
| GS-04 | Right-clicking the Click pad gives one step, “Right-click …”, naming the pad and not the menu. Control-clicking does the same | not yet verified | | | | |
| GS-05 | In Fixture Canvas, scrolling the list down with a trackpad, with momentum, gives one step with “down”, a plausible extent and the right start and end. Repeat upwards, sideways, with a mouse wheel, and with natural scrolling turned off: the direction is always that in which the list moved through its content | not yet verified | | | | |
| GS-06 | Two scrolls with a second between them give two steps, and resting two fingers on the trackpad without moving gives none | not yet verified | | | | |
| GS-07 | The image from after a scroll shows the list where it came to rest | not yet verified | | | | |
| GS-08 | Dragging the card in Fixture Canvas gives one step. In review, the dot is where the card was taken and the ring where it was dropped, and the line follows the way in between. Repeat on a Retina display and on one left of or above the main one | not yet verified | | | | |
| GS-09 | Pressing on the card and moving less than 4 points gives a click | not yet verified | | | | |
| GS-10 | Moving the pointer around for 20 seconds without pressing anything adds no step and no line to `journal.jsonl` | not yet verified | | | | |
| GS-11 | Dragging the card out of the window, and dragging Fixture Canvas far by its title bar, give a step marked incomplete that says why. Nothing after leaving is in `journal.jsonl` | not yet verified | | | | |
| GS-12 | Switching to another app with Command-Tab in the middle of a drag, and of a scroll, leaves one incomplete step each, with only what came before, and a gap | not yet verified | | | | |
| GS-13 | Scrolling, dragging and other apps stay smooth while recording. Note any “Recording incomplete” message | not yet verified | | | | |

## Text entry and focus

Record Fixture Controls as under Clicks. Type only made-up text. If the background click gives the focus to something, note it.

| ID | Item | Result | macOS | Machine | Build | Date |
|---|---|---|---|---|---|---|
| TE-01 | Clicking Note in Fixture Controls gives two steps: the click, then “Text entry: needs your input (“Note”)”, in that order and with no image on the second | not yet verified | | | | |
| TE-02 | Clicking in Note several more times while it has the focus, and typing for 10 seconds, adds a step for each click but no second text entry | not yet verified | | | | |
| TE-03 | With the focus elsewhere, reaching Note with Tab gives one text entry and no click. “Leave text field” and going back gives another | not yet verified | | | | |
| TE-04 | With Keyboard navigation turned on in System Settings, moving from Note to a button with Tab gives “Move the focus to …” with that button's label. Clicking a button gives only the click | not yet verified | | | | |
| TE-05 | Reaching Passcode with Tab, and clicking it, suspends. `journal.jsonl` has only the gap for it: no focus event, no text entry and not the word “Passcode” | not yet verified | | | | |
| TE-06 | After typing `synthetic-4929` in Note and pressing Stop, `grep -r synthetic-4929` in the session's folder finds nothing. Repeat with text that is pasted | not yet verified | | | | |
| TE-07 | The review reminds you that screenshots can show text you typed. Check the images of a click made while `synthetic-4929` is in Note: they do show it | not yet verified | | | | |
| TE-08 | The text entry cannot be marked reviewed, and the export screen names it under what has to be done. Writing an instruction or excluding it resolves it; clearing the instruction brings it back | not yet verified | | | | |
| TE-09 | Pausing while Note has the focus and resuming adds no second text entry. Entering Note during the pause gives one after Resume, with the time of the resume | not yet verified | | | | |
| TE-10 | Starting with the focus already in Note gives one text entry once recording begins | not yet verified | | | | |
| TE-11 | In a browser, a text field without a label on the local test page gives “label unavailable”; one with a label gives that label. Note what an editable area, a search field and the address bar give, and any field that gives two steps for one visit | not yet verified | | | | |
| TE-12 | In an Electron app and one with a read-only text area, note which controls give a text entry, and any focus step that nobody would expect | not yet verified | | | | |
| TE-13 | The mouse, typing and the recorded app stay smooth. Note any “Recording incomplete” message, and any click whose focus change came more than half a second later and gave its own step | not yet verified | | | | |

## Screenshots

Record Fixture Controls as under Clicks, and wait 3 seconds after each click unless the item says otherwise.

| ID | Item | Result | macOS | Machine | Build | Date |
|---|---|---|---|---|---|---|
| SS-01 | Clicking Approve gives a step with an image from before and one from after. In the session's `assets` folder, each shows Fixture Controls at that moment, sharp and in the right colours | not yet verified | | | | |
| SS-02 | Clicking "Load results" gives an image from after that shows the finished result, or is labelled "Did not settle". Note if it shows an unfinished one without that label | not yet verified | | | | |
| SS-03 | Clicks in Fixture Motion give an image from after that is labelled "Did not settle" | not yet verified | | | | |
| SS-04 | Two clicks within half a second leave the first without an image from after, or with one that does not show the effect of the second | not yet verified | | | | |
| SS-05 | With the recorder panel and another app's window partly over Fixture Controls, no image shows either of them. Note if the other window suspends the recording | not yet verified | | | | |
| SS-06 | Recording for 20 seconds without clicking adds no file to `assets` | not yet verified | | | | |
| SS-07 | After pausing, showing a made-up secret in the Note field, clearing it and resuming, no image shows the secret. Pressing Stop straight after a click saves it without an image from after, with the reason | not yet verified | | | | |
| SS-08 | Clicking Passcode adds no image of that click, and neither does reaching it with Tab | not yet verified | | | | |
| SS-09 | On a Retina display, on one at scale 1, and on one left of or above the main one, the scale and origin in `journal.jsonl` match the display, and a target's bounds times the scale give its place in the image | not yet verified | | | | |
| SS-10 | The mouse and the recorded app stay smooth with a window that fills a large display. Note any image that is unavailable because others were being saved | not yet verified | | | | |

## Menus, sheets and dialogs

Record Fixture Controls as under Clicks, and wait 3 seconds after each click unless the item says otherwise.

| ID | Item | Result | macOS | Machine | Build | Date |
|---|---|---|---|---|---|---|
| MS-01 | Opening the Colour menu, the Click pad context menu and the sheet each keep the panel at "Recording". If one suspends, note which, and whether it goes on by itself | not yet verified | | | | |
| MS-02 | Clicking Colour, waiting 3 seconds and clicking Green gives two steps: the pop-up button, not a menu item, and then "Green" as a menu item. The first has an image from after with the open menu | not yet verified | | | | |
| MS-03 | Clicking an item of the Click pad's context menu gives one step for that item. Note if the moment is marked incomplete instead | not yet verified | | | | |
| MS-04 | Clicking Open sheet, waiting 3 seconds and clicking Accept gives two steps. The sheet is in the first's image from after and the second's from before, and gone in the second's from after | not yet verified | | | | |
| MS-05 | Clicking an empty part of the sheet gives a fallback point and "Secure-field check unavailable" | not yet verified | | | | |
| MS-06 | With another app's window, showing made-up text, behind the part of an open menu that extends beyond Fixture Controls, no image shows that window or the desktop, also not through the menu. The part that nothing covers is transparent | not yet verified | | | | |
| MS-07 | With Fixture Controls near the bottom or left edge of the display so that a menu extends beyond it, a target's bounds plus `window`, minus `mapping.origin`, times the scale give its place in the image. Repeat on a Retina display and on one left of or above the main one | not yet verified | | | | |
| MS-08 | "Open dialog", "Open unrelated window" and a menu in the menu bar each suspend, and nothing of them is in `journal.jsonl` or `assets` | not yet verified | | | | |
| MS-09 | A macOS password or Touch ID prompt suspends, also when it appears as a sheet, and nothing of it is stored. Do not enter a real password | not yet verified | | | | |
| MS-10 | "Save note" with an empty Note gives an image from after with the error, saved as a file of its own | not yet verified | | | | |
| MS-11 | In a browser, a pop-up menu on the local test page, a context menu, a page's alert and a file chooser each either are recorded with nothing unrelated or suspend. Note which | not yet verified | | | | |
| MS-12 | A menu with submenus and a menu opened inside a sheet, in an app that has them, are recorded | not yet verified | | | | |
| MS-13 | With Fixture Controls across two displays of different scales, a menu on the other one gives no image, with the reason, or a correct one | not yet verified | | | | |
| MS-14 | Recording stays responsive with a menu open for 20 seconds, and nothing is added to `assets` in that time | not yet verified | | | | |
| MS-15 | Clicking Colour and then Green as quickly as possible, ten times, gives a step for each click or a "Recording incomplete" message; none is lost without one, and none names a control behind the menu | not yet verified | | | | |
| MS-16 | With the sheet, a long menu and a large sheet in another app, recording does not suspend because the lookups take too long or find nothing at an edge, and the recorded app stays smooth | not yet verified | | | | |

## Checkpoints and the pause shortcut

Start the fixture with `./scripts/fixture`, choose Fixture Controls and start recording. Keep it active unless the item says otherwise.

| ID | Item | Result | macOS | Machine | Build | Date |
|---|---|---|---|---|---|---|
| CK-01 | With Fixture Controls recording, wait 2 seconds and press Checkpoint in the panel. Steps goes up by one within about half a second. In review, the step “Checkpoint” has the app and window, an image of Fixture Controls under After, and says under Before that there is only one | not yet verified | | | | |
| CK-02 | After writing `Synthetic label` in the panel's field, Checkpoint and Return each add a step with that label, marked human-authored, and empty the field. Without a label, the step is called “Checkpoint” | not yet verified | | | | |
| CK-03 | Clicking the panel's field and typing in it keeps the state at “Recording”, also with the panel over Fixture Controls. Nothing of it appears in Fixture Controls, and typing there works again after clicking in it | not yet verified | | | | |
| CK-04 | Neither pressing Checkpoint nor clicking its field adds a click, focus change or text entry, and the panel is in no image | not yet verified | | | | |
| CK-05 | Checkpoint is unavailable while paused and while suspended, also after typing a label, which is still there after resuming | not yet verified | | | | |
| CK-06 | With the pointer resting on something in the fixture that changes when hovered, Return in the panel's field adds a checkpoint whose image shows it. Note if the hover ends when the panel is clicked | not yet verified | | | | |
| CK-07 | While Fixture Controls is active, Control-Option-Command-P changes the state to “Paused” at once and pressing it again to “Recording”. Repeat with a browser that is being recorded | not yet verified | | | | |
| CK-08 | With another app active, so that the panel says “Suspended”, the shortcut changes it to “Paused”, and returning to Fixture Controls does not resume. Pressing it there does | not yet verified | | | | |
| CK-09 | RP-05 gives the same result if the shortcut is used for pausing and resuming. The active app gets no letter and no sound from it | not yet verified | | | | |
| CK-10 | With the focus in Passcode, the shortcut does not resume, and the panel says why. Repeat with Secure Keyboard Entry turned on in Terminal, and with a permission turned off. Note if macOS does not pass on the shortcut in one of these | not yet verified | | | | |
| CK-11 | Holding the shortcut down pauses once and does not toggle | not yet verified | | | | |
| CK-12 | After giving Control-Option-Command-P to another app that registers global shortcuts, Start shows “Shortcut unavailable” in the panel and the main window, and Pause, Resume, Checkpoint and Stop work. Note the app, and if there is no message | not yet verified | | | | |
| CK-13 | After Stop, and in the library, Control-Option-Command-P does nothing in Demonstral and works in other apps again. All text of the panel can be read in light and dark, and VoiceOver reads the field, Checkpoint, and why it is unavailable | not yet verified | | | | |

## Review

Record a few clicks in Fixture Controls as under Screenshots, press Stop and review the result.

| ID | Item | Result | macOS | Machine | Build | Date |
|---|---|---|---|---|---|---|
| RV-01 | A finished recording opens with steps on the left, evidence in the centre and details on the right, readable in light and dark. In a small window they are stacked and everything can be reached | not yet verified | | | | |
| RV-02 | Selecting each step shows its own action, time, target and images, and the images are sharp. "Larger images" makes small text in them readable | not yet verified | | | | |
| RV-03 | After clicking Approve, the outline is exactly around the Approve button in the image from before. Repeat on a display at scale 1 and on a Retina display | not yet verified | | | | |
| RV-04 | RV-03 gives the same result with the window on a display left of or above the main one | not yet verified | | | | |
| RV-05 | After clicking the "Mystery" box, the marker is on the clicked point and is labelled "Click point", and the step says "Secure-field check unavailable" | not yet verified | | | | |
| RV-06 | A step without an image says why, and one from Fixture Motion says "Did not settle" | not yet verified | | | | |
| RV-07 | The goal, all text of a step and an approval gate are still there after quitting straight after typing, after closing the window with its red button straight after typing, and after reopening the app. `journal.jsonl` has not changed | not yet verified | | | | |
| RV-08 | Steps can be marked reviewed, excluded and included again. Editing a reviewed step returns it to "Needs review", and the list of undecided steps follows | not yet verified | | | | |
| RV-09 | Text fields wrap, and accept accented characters, dictation and an input method such as Japanese in the middle of wrapped text | not yet verified | | | | |
| RV-10 | After `chmod 500` on the session's folder, an edit says that it is not saved, and leaving asks first. "Try again" works after `chmod 700` | not yet verified | | | | |
| RV-11 | Everything works using only the keyboard, with visible focus that is scrolled into view, and VoiceOver reads steps with their decision, images, details and fields | not yet verified | | | | |
| RV-12 | With Fixture Controls near the left or bottom edge of the display so that the Colour menu extends beyond it, clicking Green gives a step whose outline is exactly around Green in the image from before | not yet verified | | | | |
| RV-13 | "Delete step…" asks first and says that it cannot be undone and which copies it does not remove. Return and Escape do not delete | not yet verified | | | | |
| RV-14 | After deleting a step, its events are gone from `journal.jsonl` and its images from `assets`, unless another step uses them, and that step still shows them. The same holds after reopening the app | not yet verified | | | | |
| RV-15 | Force-quitting straight after confirming a deletion leaves a recording that opens with the step either whole or gone. If it is gone, so are its images once the library has opened | not yet verified | | | | |
| RV-16 | Redacting an image: areas can be drawn, moved and resized with a mouse, a trackpad and the keyboard, and follow the pointer exactly, also with "Larger images", after scrolling and on a Retina display. Cancel and Escape leave `assets` unchanged | not yet verified | | | | |
| RV-17 | "Apply redaction…" says that it is permanent. Return and Escape do not apply it. Afterwards the areas are solid black in the app and in the file in `assets`, in every step that used the image, and the old file is gone | not yet verified | | | | |
| RV-18 | After redacting the label Approve, in turn with and without a replacement, searching the session's folder for "Approve" finds nothing, the step shows "human-provided" or "Removed by you", and every step that had it needs review | not yet verified | | | | |
| RV-19 | Force-quitting straight after confirming a redaction leaves a recording that opens with either the original image and text, or the redacted ones and no original in the folder | not yet verified | | | | |
| RV-20 | "Show workflow details" opens eight fields and lists. Empty ones say "Unspecified". Entries can be added and removed with the mouse and the keyboard, and are still there after reopening the app | not yet verified | | | | |
| RV-21 | Adding, changing or removing a branch note returns a reviewed step to "Needs review". The note is labelled "Human-authored, not observed", and the recorded time and evidence stay the same | not yet verified | | | | |
| RV-22 | Steps can be combined, split, moved and added with the buttons under "Order and grouping", and moved with Option-Up and Option-Down in the list. Each keeps showing its recorded position, and an added one says "Human-authored". The same holds after reopening the app, and `journal.jsonl` has not changed | not yet verified | | | | |
| RV-23 | Command-Z, Edit > Undo and the Undo button reverse typing, also in the workflow details and branch notes, combining, splitting, moving, adding and excluding, one after the other. In a text field, the focus stays there and typing goes on | not yet verified | | | | |
| RV-24 | After redacting a text and deleting a step, undoing as far as possible brings back neither. Searching the session's folder for the text finds nothing | not yet verified | | | | |
| RV-25 | "Show inputs" lets you add, change and remove an input of each of the six types with the mouse and with the keyboard only, with visible focus. VoiceOver reads the name, the chosen type and both checkboxes. All are still there after reopening the app | not yet verified | | | | |
| RV-26 | Below a text entry, "Use {{name}}" writes "Enter {{name}}." as the instruction, and the step can then be marked reviewed | not yet verified | | | | |
| RV-27 | After changing the name of an input that is in use, the screen says what still has the old name. "Change to {{name}}" updates it, and the reviewed steps it changes say "Needs review" | not yet verified | | | | |
| RV-28 | Highlights, arrows, labels and a crop can be added, moved, changed and removed with a mouse, a trackpad and the keyboard. They follow the pointer exactly and without lag, also with "Larger images", after scrolling and on a Retina display | not yet verified | | | | |
| RV-29 | After reopening the app, annotations are where they were and can still be changed, and the files in `assets` have not changed | not yet verified | | | | |
| RV-30 | Changing an annotation returns every step that uses the image to "Needs review". Command-Z and Shift-Command-Z, Edit > Undo and Redo and both buttons reverse it and make it again | not yet verified | | | | |
| RV-31 | After redacting an annotated and cropped image, the annotations are in the same place, the marked areas are solid black, and the old file is gone | not yet verified | | | | |
| RV-32 | VoiceOver reads each annotation with its kind, place and text | not yet verified | | | | |
| RV-33 | The timeline shows every step, idle gap of 5 seconds or more and pause at the time it happened. After waiting 20 seconds between two clicks, an idle gap of about 0:20 is there | not yet verified | | | | |
| RV-34 | Clicking marks and gaps and dragging along the timeline follow the pointer without lag, and show the step, image and time that belong there, also in a recording of several minutes | not yet verified | | | | |
| RV-35 | Playing works at 0.5x, 1x, 2x and 4x and matches a stopwatch. "Skip idle gaps and pauses" shortens it. `journal.jsonl` has not changed | not yet verified | | | | |
| RV-36 | With the recorded app open beside Demonstral, playing does nothing in it: no click, scroll, text or change of the active app | not yet verified | | | | |
| RV-37 | The timeline, the speeds, skipping and hiding work with the keyboard only, with visible focus, and VoiceOver reads the time and what was happening | not yet verified | | | | |
| RV-38 | Hiding and showing the timeline moves smoothly. With "Reduce motion" on in System Settings, also when it is turned on while the app is open, it changes at once | not yet verified | | | | |
| RV-39 | After force-quitting during a recording, its timeline ends with "Interrupted". Marks and stretches can be told apart in light and dark, and without colour | not yet verified | | | | |

## Export

Record a few clicks in Fixture Controls as under Screenshots, press Stop and press "Export…".

| ID | Item | Result | macOS | Machine | Build | Date |
|---|---|---|---|---|---|---|
| EX-01 | The screen lists what remains, and export becomes possible only with a goal, a decision for every step, an answer to every text entry, at least one included step and the final privacy check | not yet verified | | | | |
| EX-02 | Editing the goal or a step, or changing a decision, asks for the final privacy check again | not yet verified | | | | |
| EX-03 | "Export to a folder…" opens a macOS save dialog with a suggested name. Cancel exports nothing. Note whether macOS asks for access to a folder such as Documents | not yet verified | | | | |
| EX-04 | The exported folder has the five parts, `workflow.md` shows its images in a Markdown viewer, and it is still readable after moving the folder and quitting Demonstral | not yet verified | | | | |
| EX-05 | Choosing the name of an existing file, folder or export of another demonstration, and pressing Replace in the save dialog, says "Not exported" and leaves it unchanged. No hidden `.demonstral-export-` folder is left | not yet verified | | | | |
| EX-06 | After redacting the label Approve and the button in every image, excluding a step and deleting another, the folder shows nothing of them. Searching it for the window title finds nothing | not yet verified | | | | |
| EX-07 | The session is "Completed" after an export, and "In review" after an edit | not yet verified | | | | |
| EX-08 | Exporting to an external disk, such as one formatted as exFAT, and to a network folder works or fails with a clear message | not yet verified | | | | |
| EX-09 | The export screen works using only the keyboard with visible focus, and VoiceOver reads each requirement with its state | not yet verified | | | | |
| EX-10 | Before every step has a decision, "Show Markdown preview" shows a draft of the guide with its images. It scrolls with a trackpad and the keyboard, cannot be edited, and disappears after an edit | not yet verified | | | | |
| EX-11 | Changing a workflow detail asks for the final privacy check again, and the number of unresolved items is the number of unresolved questions on screen, in `manifest.json` and in `workflow.md` | not yet verified | | | | |
| EX-12 | The preview shows every part of the guide with sharp final images, including redactions, and matches `workflow.md` and `screenshots/` in the exported folder | not yet verified | | | | |
| EX-13 | The numbers of steps, screenshots, excluded steps, unresolved items and approval gates are those under `counts` in `manifest.json` | not yet verified | | | | |
| EX-14 | After an export, "Show in Finder" opens Finder with the folder selected. After moving the folder, it says that it cannot be shown | not yet verified | | | | |
| EX-15 | Exporting to the same place again asks "Replace the earlier export?". Return and Escape keep the old one. "Replace export" replaces the whole folder, also after Finder has shown it, and no hidden `.demonstral-export-` folder is left | not yet verified | | | | |
| EX-16 | After adding a file of your own to an exported folder, replacing it says "Not exported" and leaves everything unchanged | not yet verified | | | | |
| EX-17 | "Cancel export" during the export of a long recording, over an earlier one, leaves the earlier one unchanged | not yet verified | | | | |
| EX-18 | After deleting an image from the session's `assets`, opening "Export…" names the step and export is not possible | not yet verified | | | | |
| EX-19 | After moving, combining and adding steps, `workflow.md` has them in the order of the guide, names the recorded events of each, and marks the added one as human-authored | not yet verified | | | | |
| EX-20 | Two inputs with the same name, an unknown `{{name}}` in a step and an unconfirmed example each block the export, and the export screen names the input or the step | not yet verified | | | | |
| EX-21 | Changing an input asks for the final privacy check again. `workflow.md` and `workflow.json` have every input with its type, whether it is required, description, options and confirmed example | not yet verified | | | | |
| EX-22 | "ZIP file" under Format exports one `.zip`. Opening it in Finder gives a folder with the same files as a folder export, and only `exportedAt` in `manifest.json` differs | not yet verified | | | | |
| EX-23 | "Text-only Markdown" exports one `.md` file that matches the preview, has no images and names each one that is left out, and has the approval gates and the gaps in the recording | not yet verified | | | | |
| EX-24 | Exporting a ZIP or text-only file over an earlier one of the same demonstration asks first. Over any other file, or a text-only export that you have edited, it says "Not exported" and leaves it unchanged | not yet verified | | | | |
| EX-25 | "Show in Finder" selects an exported ZIP or Markdown file. The save dialog suggests a name with the right ending, and a name typed without it gets it | not yet verified | | | | |
| EX-26 | The format can be chosen using only the keyboard with visible focus, and VoiceOver reads which one is chosen | not yet verified | | | | |
| EX-27 | Exported images have the annotations exactly as on the review screen and in the preview, sharp on a Retina display, and `workflow.md` describes them as human-authored | not yet verified | | | | |
| EX-28 | An exported cropped image opens in Preview with the size of the crop, and nothing outside the crop is in it | not yet verified | | | | |

## Keyboard and VoiceOver

[`accessibility.md`](accessibility.md) lists the keys, and what VoiceOver is known not to get. Use Fixture Controls and synthetic content only.

| ID | Item | Result | macOS | Machine | Build | Date |
|---|---|---|---|---|---|---|
| KV-01 | With "Keyboard navigation" both off and on in System Settings, and without touching the mouse or trackpad: create a demonstration, select a window, record, stop, review every step and export. Note where the mouse was needed | not yet verified | | | | |
| KV-02 | While Fixture Controls is being recorded, Control-Option-Command-R moves the keyboard to the panel with a visible focus ring. The state stays "Recording" and Fixture Controls stays the active app | not yet verified | | | | |
| KV-03 | Pressing it again, and Escape, each give the keyboard back: typing in Note works again without a click. The panel does not visibly flicker, and stays above other apps. Repeat with a browser that is being recorded, and over a full-screen app | not yet verified | | | | |
| KV-04 | In the panel, Tab reaches Pause, Stop, the label field and Checkpoint. Each works with the keyboard while recording, and the checkpoint shows Fixture Controls. Nothing done in the panel becomes a step apart from that | not yet verified | | | | |
| KV-05 | After Pause in the panel, going back to Fixture Controls and to the panel again, Resume works from the keyboard. "Add this window" does too, when it is offered | not yet verified | | | | |
| KV-06 | After giving Control-Option-Command-R to another app that registers global shortcuts, Start shows "Shortcut unavailable" for it, and the pause shortcut still works | not yet verified | | | | |
| KV-07 | After Stop, Control-Option-Command-R does nothing in Demonstral and works in other apps again | not yet verified | | | | |
| KV-08 | The focus ring can be seen on every control, in light and dark, on a selected step, and on a light and a dark screenshot | not yet verified | | | | |
| KV-09 | Tab follows the order on screen in the library, setup, review, export and each editor. At the smallest window size, what gets the focus is scrolled into view, and Page Up, Page Down, Home and End scroll | not yet verified | | | | |
| KV-10 | After cancelling and after confirming each question (delete a demonstration or step, apply a redaction, replace an export), after the save dialog and after Escape in each editor, the focus can be seen and is near where it was | not yet verified | | | | |
| KV-11 | Redaction areas, highlights, arrows, labels and a crop can be added, moved, resized and removed with the keyboard only, and stay in view with "Larger images" | not yet verified | | | | |
| KV-12 | The timeline can be gone through, scrubbed and played with the keyboard only | not yet verified | | | | |
| KV-13 | With "Reduce motion" on, and after turning it on while the app is open, nothing slides or fades. Without it, only the timeline panel moves | not yet verified | | | | |
| KV-14 | With the display set to greyscale under Color filters, every recording, review, permission, warning and error state can be told apart. All text can be read in light and dark | not yet verified | | | | |
| KV-15 | With VoiceOver on, a demonstration can be created, set up, recorded, reviewed and exported without looking at the screen. Note what is not read or cannot be pressed | not yet verified | | | | |
| KV-16 | VoiceOver reads each control with a label that makes sense by itself, says "unavailable" where that applies, and reads the shortcut of Pause as help | not yet verified | | | | |
| KV-17 | VoiceOver reads the timeline as a slider with its time, and its increment and decrement go to the next and previous item | not yet verified | | | | |
| KV-18 | VoiceOver's own keys do not make the recording suspend or add steps. Note whether Control-Option-Command-P and -R still work, because VoiceOver uses Control-Option itself | not yet verified | | | | |
| KV-19 | The gaps listed in `docs/accessibility.md` are as described, and there are no others. Note how text fields are read while typing | not yet verified | | | | |

## Local only and logs

Follow [Watch the app for connections](local-only.md#watch-the-app-for-connections). Any network socket is a failure.

| ID | Item | Result | macOS | Machine | Build | Date |
|---|---|---|---|---|---|---|
| LO-01 | `./scripts/watch-network` ends with `PASS` after recording, review, preview and all three export formats in one run. Note how often it looked | not yet verified | | | | |
| LO-02 | The same run includes a remote image in an instruction. The preview shows it as text, and no browser opens | not yet verified | | | | |
| LO-03 | After that run, searching what macOS logged for the app finds none of the texts, labels and titles | not yet verified | | | | |
| LO-04 | With Wi-Fi off and no cable, recording, review, preview and all three export formats work the same | not yet verified | | | | |
| LO-05 | In `~/Library/Logs`, including `DiagnosticReports`, there is no file of Demonstral with any of the texts | not yet verified | | | | |

## Long recordings

[`baseline.md`](baseline.md) has figures from a synthetic recording, without a screen or a real event tap. These need a person.

| ID | Item | Result | macOS | Machine | Build | Date |
|---|---|---|---|---|---|---|
| BL-01 | After recording Fixture Controls for at least 30 minutes with long breaks, the timeline follows the arrow keys and the pointer without a noticeable delay | not yet verified | | | | |
| BL-02 | During that recording, clicking, dragging and scrolling in other apps feel the same as without Demonstral | not yet verified | | | | |

## Pilot kit

Follow [`pilots/README.md`](pilots/README.md). These items are about whether its instructions can be carried out as written. What an agent makes of the bundles goes on the scoring sheets.

| ID | Item | Result | macOS | Machine | Build | Date |
|---|---|---|---|---|---|---|
| PK-01 | Scenario 1 can be recorded in a private browser window, reviewed and exported as written, and the export passes the privacy review | not yet verified | | | | |
| PK-02 | The same for scenario 2. Calculator cannot be chosen once it is blocked, switching to it suspends, and nothing of it is in the bundle | not yet verified | | | | |
| PK-03 | The same for scenario 3. The bundle has the approval gate before the placeholder step, and nothing of the sensitive page | not yet verified | | | | |
| PK-04 | The screenshots-only set of each export has as many images as its manifest counts, and nothing else | not yet verified | | | | |

## Fixture app

Build and launch with `./scripts/fixture`. The controls are described in [`fixture/README.md`](../fixture/README.md).

| ID | Item | Result | macOS | Machine | Build | Date |
|---|---|---|---|---|---|---|
| FX-01 | Four windows open without overlapping, and no text field has focus | not yet verified | | | | |
| FX-02 | Every control in Fixture Controls behaves as its table describes | not yet verified | | | | |
| FX-03 | "Open unrelated window" opens a new window on every click | not yet verified | | | | |
| FX-04 | The list scrolls both ways, and the card can be dragged | not yet verified | | | | |
| FX-05 | Fixture Motion keeps moving, including while a menu is open | not yet verified | | | | |
| FX-06 | The appointment flow runs from choices to "Demo finished" | not yet verified | | | | |
| FX-07 | Accessibility Inspector finds no label on the "Mystery" box, and finds one on Approve | not yet verified | | | | |

## Capture trial

Start the fixture with `./scripts/fixture`, then follow [How to run the probe](capture-trial.md#how-to-run-the-probe). "Probe" means `cargo run -p demonstral-platform --example probe --`. After each run, copy what you learn into the findings table in that document.

| ID | Item | Result | macOS | Machine | Build | Date |
|---|---|---|---|---|---|---|
| CT-01 | With all three permissions off, the probe names each as MISSING, takes no screenshot, prints no target and exits with an error | not yet verified | | | | |
| CT-02 | With only Input Monitoring on, "listen-only tap enabled" appears and clicks in the window are printed. Repeat with only Accessibility on, and note which permission is enough | not yet verified | | | | |
| CT-03 | With all three on, clicking Approve prints `AXButton`, the label "Approve", its bounds and a screenshot size | not yet verified | | | | |
| CT-04 | Clicking the "Mystery" box prints no label for it, and does not name another control | not yet verified | | | | |
| CT-05 | Double-click, right-click and scroll print the right count, button and direction, and "window in event" agrees | not yet verified | | | | |
| CT-06 | With Fixture Canvas selected, dragging the card prints a start, an end and a number of drag events | not yet verified | | | | |
| CT-07 | Clicking Passcode, or reaching it with Tab, prints "secure field" with no label and no screenshot, including of any popup that opens. System secure input turns on, then off after "Leave text field" | not yet verified | | | | |
| CT-08 | The Colour menu, the Click pad context menu and the sheet are each "tied to the selected window". Note whether each gets a screenshot or it is withheld because focus could not be read | not yet verified | | | | |
| CT-09 | The dialog and the unrelated window are never "tied"; both are "not captured" | not yet verified | | | | |
| CT-10 | Clicks in other windows and apps are only counted, and switching app prints no app name or title | not yet verified | | | | |
| CT-11 | While the probe runs, turn off Accessibility, Input Monitoring and Screen Recording in separate runs. Each time the probe stops with a reason within a second (for Screen Recording, at the latest when you next click Approve), and the mouse and keyboard keep working | not yet verified | | | | |
| CT-12 | With Accessibility on, the sandboxed probe reports whether it can find a target | not yet verified | | | | |
| CT-13 | On a Retina display, screenshot pixels are twice the size in points | not yet verified | | | | |
| CT-14 | On a display left of or above the main one, window points and target bounds are still correct | not yet verified | | | | |
| CT-15 | CT-02, CT-03, CT-07 and CT-08 give the same results on macOS 14 | not yet verified | | | | |

## Notes

None yet.
