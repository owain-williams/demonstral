# Keyboard, focus, motion, contrast and VoiceOver

What Demonstral does for people who use the keyboard, VoiceOver or reduced motion, and what it cannot do yet.

**No person has checked any of this on a real Mac yet.** The keyboard, the order of focus and the labels are tested automatically, with a stand-in for macOS. Whether macOS passes on the keys and VoiceOver reads the labels is listed as "not yet verified" under KV in the [checklist](real-mac-checklist.md#keyboard-and-voiceover).

## Keyboard

Everything can be done with these keys. When the app opens, nothing has the focus until you press Tab.

| Where | Keys | What they do |
|---|---|---|
| Everywhere | Tab, Shift-Tab | Next or previous control |
| | Return or Space | Press the control. In a text field they type, or do what the field says |
| | Command-N | New demonstration, except during a recording |
| | Escape or Command-[ | Back, or cancel what is open |
| | Command-Z, Shift-Command-Z | Undo and redo, while reviewing |
| | Up, Down, Page Up, Page Down, Home, End | Scroll, unless the control with the focus uses the key itself |
| Any app, while recording | Control-Option-Command-P | Pause or resume |
| | Control-Option-Command-R | Move the keyboard to the recorder panel, and back |
| Recorder panel | Return in the label field | Add a checkpoint |
| | Escape | Give the keyboard back to the app being recorded |
| List of steps | Up, Down, Home, End | Select a step |
| | Option-Up, Option-Down | Move the step in the guide |
| Timeline | Left, Right | Previous or next item |
| | Shift-Left, Shift-Right | One second back or forward |
| | Home, End | Start or end |
| | Space | Play or pause |
| Redaction area, highlight, arrow, label, crop | Tab | Next one |
| | Arrow keys | Move it by 4 points |
| | Shift with the arrow keys | Resize it by 4 points, or move the tip of an arrow |
| | Delete | Remove it |

**The recorder panel** needs its own shortcut because it belongs to no app switcher. Going to the Demonstral window with Command-Tab instead suspends the recording, since that window is not one you chose; that window has Pause, Resume and Stop, but no Checkpoint. Like the pause shortcut, Control-Option-Command-R is a system hot key, so Demonstral sees no other key. If macOS refuses it, the panel and the window say so.

## Focus

- What has the focus has a ring. Inside an image, the ring has a light and a dark line, so that it shows on any screenshot.
- Tab follows the order on screen. In the review that is the list of steps, the evidence, the details, then the timeline.
- What gets the focus from the keyboard is scrolled into view.
- Controls that are unavailable are skipped. If the control with the focus becomes unavailable it keeps the focus until you move on, and if it disappears, the focus goes to the next one around it.
- Opening a screen puts the focus on its first useful control. Going back to the library puts it on the demonstration you came from. Closing an editor or a question puts it back on or near the control that opened it. Questions such as "Delete?" and the save dialog are macOS dialogs, and leave the focus where it was.

## States

Every state is written out, and colour only repeats it: Recording, Paused, Suspended with its reason, Needs review, Reviewed, Excluded, Done, To do, "✓ Allowed", "! Not allowed", "✓ Selected". Warnings and errors have a heading in words. On the timeline, incomplete evidence is a triangle, and the line below says what is there.

## Reduced motion

Hiding and showing the timeline is the only movement in the app. With "Reduce motion" on in System Settings it happens at once. The setting is read when the app opens, when its window becomes active and when the timeline is used. Playing a recording changes the selected step from time to time, but moves nothing by itself apart from the position on the timeline, which shows the time.

## Contrast

Contrast ratios as defined by WCAG 2, calculated from the colours in the code. All text is held to 4.5:1, also where it is large and 3:1 would do. Rings, edges and marks are held to 3:1. A test in `crates/app/src/theme.rs` calculates them again and fails if one is too low or differs from this table.

| Appearance | Pair | Ratio | Needed |
|---|---|---|---|
| Light | Text on the background | 15.95 | 4.5 |
| Light | Text on a surface | 17.98 | 4.5 |
| Light | Text on a selection | 14.89 | 4.5 |
| Light | Quiet text on the background | 5.67 | 4.5 |
| Light | Quiet text on a surface | 6.39 | 4.5 |
| Light | Quiet text on a selection | 5.29 | 4.5 |
| Light | Selected window | 4.78 | 4.5 |
| Light | Main button, Recording | 5.82 | 4.5 |
| Light | Label on an image | 4.78 | 4.5 |
| Light | Reviewed, Done | 6.02 | 4.5 |
| Light | Needs review, To do | 5.25 | 4.5 |
| Light | Excluded, Paused, Suspended | 5.67 | 4.5 |
| Light | Focus ring on the background | 4.78 | 3 |
| Light | Focus ring on a surface | 5.39 | 3 |
| Light | Focus ring on a selection | 4.47 | 3 |
| Light | Edge of a control on the background | 5.67 | 3 |
| Light | Edge of a control on a surface | 6.39 | 3 |
| Light | Warning mark on the timeline | 5.92 | 3 |
| Light | Warning mark on the timeline with the focus | 4.91 | 3 |
| Dark | Text on the background | 15.95 | 4.5 |
| Dark | Text on a surface | 13.89 | 4.5 |
| Dark | Text on a selection | 10.53 | 4.5 |
| Dark | Quiet text on the background | 9.02 | 4.5 |
| Dark | Quiet text on a surface | 7.86 | 4.5 |
| Dark | Quiet text on a selection | 5.95 | 4.5 |
| Dark | Selected window | 9.32 | 4.5 |
| Dark | Main button, Recording | 5.82 | 4.5 |
| Dark | Label on an image | 9.32 | 4.5 |
| Dark | Reviewed, Done | 6.02 | 4.5 |
| Dark | Needs review, To do | 5.25 | 4.5 |
| Dark | Excluded, Paused, Suspended | 5.67 | 4.5 |
| Dark | Focus ring on the background | 9.32 | 3 |
| Dark | Focus ring on a surface | 8.11 | 3 |
| Dark | Focus ring on a selection | 6.15 | 3 |
| Dark | Edge of a control on the background | 9.02 | 3 |
| Dark | Edge of a control on a surface | 7.86 | 3 |
| Dark | Warning mark on the timeline | 5.07 | 3 |
| Dark | Warning mark on the timeline with the focus | 3.84 | 3 |

A screenshot can have any colour, so text on one has its own background. The number on a redaction area that is not applied yet is white on black that lets 40% through: about 5.7:1 on a white screenshot, and more on any other. Unavailable controls use the quiet text colour, and so are included.

## VoiceOver

GPUI 0.3.0 passes roles, labels, values and states to macOS through AccessKit. Demonstral gives each control a label, including the images, the areas on them and the state of each step, and the timeline is a slider that can be moved with VoiceOver's increment and decrement. A test goes through the controls that Tab reaches and fails if one has no label.

**Known gaps**, found by reading the source of GPUI and AccessKit:

| Gap | What Demonstral does instead |
|---|---|
| A control cannot be marked as unavailable | Its label ends in "unavailable", and the reason is in the text nearby |
| Changes cannot be announced: a new state, an error or a finished export is not read by itself | It stays on screen as text, to be read by going there. While recording, this includes "Suspended" |
| Keyboard shortcuts of a control are not passed on | The most important ones are in the control's help text, which VoiceOver may read after a pause |
| Options in a list are given to macOS as plain text, and list items as groups | The label has the state in words, such as the decision of a step |
| Where a control does not handle VoiceOver's "press" itself, GPUI clicks its centre, which misses if it is scrolled out of view | Move the keyboard focus to it, which scrolls it into view, and press Return |
| A field cannot be marked as required or wrong, or be tied to its visible label | The field has its own label, and what is wrong is written nearby |
| Text fields give macOS their content, but reading letter by letter or following the selection may not work | None. Not tried yet |
| The outline that shows a window on screen during setup is not described | The list says which windows are selected |
