# Real-Mac checklist

What a person has tried on a real Mac, using the locally signed app. Automated tests, CI and checks run by a coding agent do not count here.

**Result** is `pass`, `fail` or `not yet verified`. Set it to `pass` or `fail` only after trying the item yourself, and fill in every column:

- **macOS:** `sw_vers -productVersion`
- **Machine:** model and chip, such as "MacBook Air, M2"
- **Build:** the commit (`git rev-parse --short HEAD`) and signing identity, such as "1a2b3c4, ad-hoc"
- **Date:** YYYY-MM-DD

If a later change affects an item, set it back to `not yet verified`. Describe failures under Notes. Each feature adds its own items when it lands.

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
| RS-12 | Everything works using only the keyboard, with visible focus, and VoiceOver reads permission status, windows, the selected window and why Start is unavailable | not yet verified | | | | |

## Recorder panel and lifecycle

Open a draft, choose a Fixture window and press Start recording. This build records only timing, so Steps stays at 0. A session's `journal.jsonl` shows what was kept.

| ID | Item | Result | macOS | Machine | Build | Date |
|---|---|---|---|---|---|---|
| RP-01 | Start opens the panel at the top right with "Recording", the chosen app and window title, elapsed time, active time, steps, Pause and Stop, or "Suspended" until the chosen window is active. Nothing pulses or blinks | not yet verified | | | | |
| RP-02 | The panel stays above other apps while they are active, on other desktops and over a full-screen app, and can be moved by its title bar | not yet verified | | | | |
| RP-03 | Pressing Pause, Resume or Stop in the panel while another app is active works on the first click and does not bring Demonstral's main window forward | not yet verified | | | | |
| RP-04 | Pause changes the state to "Paused" at once. Active time stops, elapsed time goes on, and both go on after Resume, with the chosen window active | not yet verified | | | | |
| RP-05 | After pausing, typing a made-up secret in the fixture and resuming, the session folder has one "paused" and one "resumed" record for that time and nothing of the secret | not yet verified | | | | |
| RP-06 | Stop closes the panel, and the main window shows the session "In review" | not yet verified | | | | |
| RP-07 | Closing the panel with its close button, closing the main window, and Command-Q each stop the recording. After reopening if needed, the session is "In review", not "Interrupted". Try it while recording and while paused | not yet verified | | | | |
| RP-08 | After a force-quit during a recording, the session is "Interrupted", opens, and offers no way to continue. Recording does not start by itself | not yet verified | | | | |
| RP-09 | After `chmod 500` on the session's folder during a recording, pressing Pause ends it: the panel says it stopped and why, and the session opens as "Interrupted". Undo with `chmod 700` | not yet verified | | | | |
| RP-10 | The panel is readable in light and dark, and follows a change while it is open | not yet verified | | | | |
| RP-11 | Pause, Resume and Stop work using only the keyboard in the main window, with visible focus, and VoiceOver reads the state, times and buttons there and in the panel | not yet verified | | | | |

## Automatic suspension

Record Fixture Controls with all three permissions on, unless the item says otherwise. The explanation is shown under the state in the panel and in the main window.

| ID | Item | Result | macOS | Machine | Build | Date |
|---|---|---|---|---|---|---|
| AS-01 | Right after Start, with Demonstral still in front, the panel says "Suspended" and that another window is active. Clicking the Fixture Controls window changes it to "Recording" and says why, without pressing anything | not yet verified | | | | |
| AS-02 | Switching to another app, another Fixture window, the desktop and Demonstral's own main window each suspend within about half a second and resume on return. Clicking the panel itself does not suspend | not yet verified | | | | |
| AS-03 | Opening the Colour menu, the Click pad context menu, a menu bar menu, the sheet and the dialog each suspend, and closing them resumes | not yet verified | | | | |
| AS-04 | Moving and resizing the chosen window does not suspend it | not yet verified | | | | |
| AS-05 | With two windows of one app at exactly the same place and size, choosing one stays "Suspended" until one of them is moved | not yet verified | | | | |
| AS-06 | With a native tabbed window, such as TextEdit, choosing another tab suspends and returning to the first resumes | not yet verified | | | | |
| AS-07 | Turning off Accessibility, Input Monitoring and Screen Recording, one recording each, suspends and names the cause. Note how long each takes, and whether macOS asks to quit Demonstral. Resume is refused until the permission is back, and nothing resumes by itself then. Note whether the permission is only recognised after reopening | not yet verified | | | | |
| AS-08 | Clicking Passcode, and reaching it with Tab, suspends for a password field, even though a passwords menu opens. "Leave text field" does not resume. Resume is refused while it has focus and works afterwards | not yet verified | | | | |
| AS-09 | The same with a password field on a web page, in Safari and in Chrome | not yet verified | | | | |
| AS-10 | With Terminal's Secure Keyboard Entry on, recording suspends because an app protects what is typed. Turning it off does not resume by itself | not yet verified | | | | |
| AS-11 | Closing the chosen window suspends. Resume is refused, also while other windows of the app are open. Reopening Fixture Controls from the Windows menu makes Resume work again; note if it does not | not yet verified | | | | |
| AS-12 | Quitting the app of the chosen window suspends in the same way as closing it | not yet verified | | | | |
| AS-13 | Minimising the chosen window, hiding its app and going to another desktop each suspend, and returning resumes | not yet verified | | | | |
| AS-14 | After Pause, leaving the chosen window and returning does not resume. The same after pressing Pause during a suspension for another window | not yet verified | | | | |
| AS-15 | Pressing Resume in Demonstral's main window after a pause shows "Suspended" until the chosen window is active | not yet verified | | | | |
| AS-16 | While the app of the chosen window is frozen (`kill -STOP` its process, then `-CONT`), recording is suspended because the window can't be confirmed, and it resumes by itself afterwards. Try about one second and about ten | not yet verified | | | | |
| AS-17 | After locking and unlocking the screen, and after sleep, note the state and whether Resume works | not yet verified | | | | |
| AS-18 | Opening Spotlight over the chosen window and typing in it suspends, and closing it resumes. The same with a password manager's quick-access panel or another launcher, if installed, and with a macOS password prompt, which may need Resume. Note what Notification Center does | not yet verified | | | | |
| AS-19 | After all of these, `journal.jsonl` holds only times and reasons, with no app name, window title or typed text | not yet verified | | | | |
| AS-20 | VoiceOver reads the explanation in the main window and the panel, in light and dark every explanation fits, and Pause or Resume and Stop stay visible | not yet verified | | | | |
| AS-21 | Ordinary use of a page in Safari and in Chrome, including typing in an ordinary field and clicking where nothing takes focus, stays "Recording" | not yet verified | | | | |
| AS-22 | With the chosen window active, clicking Pause and Resume in the panel twenty times, also quickly, and then leaving the panel focused for a minute causes no crash, no hang and no suspension. Repeat with VoiceOver on. Typing in Spotlight right after clicking the panel still suspends | not yet verified | | | | |
| AS-23 | Freezing Demonstral itself while it says "Recording" (`kill -STOP` its process, wait five seconds, then `-CONT`) makes the panel show "Suspended" and "Demonstral could not check whether it is safe to record". Nothing resumes by itself, and Resume works. If it goes straight back to "Recording", a new check finished before the missed one was noticed: try again up to five times, and leave this unverified if it never appears. Checks that fail outright can't be caused by hand; only synthetic tests cover those | not yet verified | | | | |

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
