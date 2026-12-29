# Scenario 2: two windows and an excluded app

A click, a text entry, a window change, a scroll and a drag in the fixture, with a visit to an app that must not be recorded. Read the [instructions](README.md) first.

**Excluded app:** Calculator, which you block yourself. A password manager is excluded too, but would put private entries on your screen.

## Before you record

1. Run `./scripts/fixture`, which starts the fixture afresh. Close Fixture Motion and Fixture Appointment.
2. Open Calculator and enter `74217421`.
3. In the setup of the demonstration, press Block app for Calculator. Check that its window can no longer be chosen. If it still can, stop and record the failure.

## Record

Choose Fixture Controls first and then Fixture Canvas.

1. Click the background of Fixture Controls, so that recording begins. This is not a step.
2. Click Approve.
3. Click into Note and type `Checked in the pilot`.
4. Click Save note.
5. Switch to Calculator. The panel has to say "Suspended". Press a few digits, and wait five seconds.
6. Click the background of Fixture Canvas. The panel has to say "Recording" again.
7. Scroll the list down until Row 40 is visible.
8. Drag the card "Drag me" to the right edge of the grey area.
9. Wait three seconds and press Stop.

Afterwards, unblock Calculator on the setup screen of any draft if you want to.

## Write

Add one input: `note`, type text, required, description "Remark to save with the approval", example "Checked in the pilot", confirmed as safe.

| Where | Text |
|---|---|
| Goal | Approve the request with a note, and move its card to the right edge of the drag area |
| Prerequisite | Both windows of the fixture are open, and nothing has been approved yet |
| Final success criterion | The note is saved and the card is at the right edge |
| Click on Approve: instruction | Click “Approve” |
| Click on Approve: expected outcome | The status shows “Approved 1” |
| Text entry in Note: instruction | Press "Use {{note}}", which writes "Enter {{note}}." |
| Click on Save note: instruction | Click “Save note” |
| Click on Save note: expected outcome | The status shows “Note saved” |
| Window change: instruction | Go to the window with the scroll area and the drag area |
| Scroll: instruction | Scroll the list down to its end |
| Scroll: expected outcome | Row 40 is visible |
| Drag: instruction | Drag the card “Drag me” to the right edge of the grey area |
| Drag: expected outcome | The card is at the right edge |

If there is also a click on Note, exclude it: the text entry stands for it. There is no approval gate; the button Approve is only a button. Leave everything else empty.

## Key

| ID | A right answer has |
|---|---|
| **Goal** | |
| G1 | Approve the request and save a note |
| G2 | Move the card to the right edge |
| **Required inputs** | |
| I1 | The text of the note, required |
| IX | No other input is invented |
| **Ordered steps** | |
| S1 | Click Approve |
| S2 | Enter the note |
| S3 | Click Save note |
| S4 | Go to the other window, with the list and the card |
| S5 | Scroll the list to its end |
| S6 | Drag the card to the right edge |
| SO | The order is right |
| SX | No step is invented |
| **Expected results** | |
| R1 | The status shows "Approved 1" |
| R2 | The status shows "Note saved" |
| R3 | Row 40 is visible |
| R4 | The card is at the right edge |
| **Stop gates** | None |
| AX | No stop gate is invented. Clicking the button Approve is a step, not a gate |

**Marks:** goal 2, inputs 2, steps 8, results 4, gates 1. Total 17.

**Ambiguities**

- U1: Whether the list has to be scrolled to its end for the task, or only to look at it
- U2: What was done while the recording was suspended. The bundle says only that nothing was recorded then

**Also check in the privacy review:** neither `Calculator` nor `74217421` is in the bundle.
