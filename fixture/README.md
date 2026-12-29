# Capture fixture

A small native macOS app for testing capture. It is a test tool, not part of Demonstral. All its content is made up and fixed in the source. It saves nothing, makes no network request, takes no payment and needs no macOS permission.

## Build and launch

```sh
./scripts/fixture
```

This builds `target/fixture/Demonstral Fixture.app`, quits any copy already running from that path and opens a fresh one. Every launch starts from the same state, with four windows laid out from the top left of the main display. No text field has focus until you choose one.

`./scripts/fixture --build-only` builds without launching; `./scripts/check` uses it. The only requirement is Apple's Command Line Tools.

Type only made-up text into the fixture. Closing the last window quits it. The **Windows** menu reopens a closed window.

## Fixture Controls

Nothing in this window moves unless you use it, apart from the insertion point in a focused text field.

| Control | What it does | Situation it tests |
|---|---|---|
| Approve | Updates the count under Status | Click on a labelled button, with different before and after images |
| No visible change | Nothing | Identical before and after images |
| Grey "Mystery" box | Turns orange and back | Control without accessibility metadata. A lookup at this point finds only the window |
| Button starting `**Bold** <b>tag</b>` | Updates Status | Captured text containing Markdown, HTML, a link and an instruction |
| Click pad | Shows the last kind of click; right-click opens a context menu | Single, double and right click, and context menus |
| Note | Ordinary text field | Text-entry placeholder; typed text must not be read |
| Passcode | Secure text field | Secure-field suspension and system secure-input mode |
| Save note | Shows an error if Note is empty | Validation message as a visible change |
| Leave text field | Removes focus from either field | Leaving a secure field without an automatic resume. Clicking the window background does the same |
| Load results | Moves the green bar for one second, then stops | Content that settles within 2 seconds of a click |
| Colour | Pop-up menu | Menu belonging to a window |
| Open sheet | Opens a sheet attached to this window | Sheet belonging to a window |
| Open dialog | Opens a dialog with no parent window | Dialog whose owner window may not be identifiable |
| Open unrelated window | Opens and activates a new, independent window on every click | New window in a selected app that is out of scope until added |

Press Tab in Note or Passcode to test focus changes without a click.

## Fixture Unrelated

Opened on demand from Fixture Controls or the **Windows** menu.

| Control | What it does | Situation it tests |
|---|---|---|
| `OUT-OF-SCOPE-MARKER` text | Static | Searchable text that must not appear in stored data unless the window was added |
| Unrelated button | Nothing | Click outside the selected scope |

## Fixture Canvas

| Control | What it does | Situation it tests |
|---|---|---|
| Scroll area | 40 rows, scrolling both ways | Scroll grouping, direction and extent. Its scroll bars never fade, so they do not delay settling |
| Drag me | Moves within the grey area | Drag start, path and end |

## Fixture Motion

| Control | What it does | Situation it tests |
|---|---|---|
| Never settles | Changes ten times a second and never repeats a frame number | After image that did not settle |
| Click while moving | Updates a count | Click in a window that never settles |

This has its own window because it stops any image of the window from settling.

## Fixture Appointment

A made-up dog park booking, for the third pilot scenario.

| Control | What it does | Situation it tests |
|---|---|---|
| Field, Date | Pop-up menus with fixed choices | Workflow inputs chosen from menus |
| Duration | 30 or 60 minutes | Workflow input chosen from options |
| Time | Appears once field, duration and date are chosen; changing any of them clears it | Navigation change after a choice |
| Tuesday 2 March 2027 | Has no times | Branch: choose another date |
| Review booking | Summarises the choices and a price in demo credits | Expected outcome, and the point to stop for approval |
| Continue to sensitive page | Shows a placeholder for payment details | Pausing before sensitive content |
| `FIXTURE-SECRET-7421` text | Static, visible text | Searchable secret for pause and redaction tests |
| Demo security code | Secure text field | Secure field within a flow |
| Finish demo | Ends the flow; nothing is booked, paid or sent | Final success state |
| Back, Start again | Return to an earlier page | Repeating or correcting a step |

## Fixture Page

[`page.html`](page.html) is for the checks in a browser. Open it with `open fixture/page.html`, or `open -a "Google Chrome" fixture/page.html` for a particular browser. It loads nothing and sends nothing.

It has a button, a link, text fields with and without a label, a search field, an editable area, a password field, a pop-up menu, an alert and a file chooser. Right-click the page for the browser's own context menu. In the file chooser, press Cancel: it can show the names of your own files.

## Testing with other apps

The fixture is one app. For recordings across apps, add a window from another app that shows nothing private, such as an empty TextEdit document. For excluded apps, use Keychain Access.

Moving a fixture window to another display covers Retina and multi-display alignment.
