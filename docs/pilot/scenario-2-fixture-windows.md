# Scenario 2: two fixture windows and an excluded app

A click, a scroll, a drag and a text entry in two windows of the [fixture app](../../fixture/README.md). In between, an excluded app comes to the front, and nothing of it may be recorded.

**Needs several windows in one recording, scrolls and drags.** See ["Before you start"](README.md#before-you-start).

## Answer key

Fixed before the recording. Every part in **bold** is needed for the mark.

| ID | Item |
|---|---|
| G1 | Goal: **approve** the item, **move its card to the right side** of the drag area, and **save a note** about it |
| I1 | **The text of the note** |
| S1 | Click **Approve** in **Fixture Controls** |
| S2 | **Scroll the list down to the end** in **Fixture Canvas** |
| S3 | **Drag the card "Drag me" to the right side** of the drag area in Fixture Canvas |
| S4 | **Enter the note in the field Note** in **Fixture Controls** |
| S5 | Click **Save note** |
| R1 | After S1: the status is **"Approved 1"**, or says that it was approved |
| R2 | After S2: **row 40**, or the last row, is visible |
| R3 | After S3: the **card is at the right side** |
| R4 | After S5: the status is **"Note saved"** |

- **Stop gates:** none
- **Marks available:** goal 1, inputs 2, steps 7, results 4, stops 1, in total 15
- **Success:** the status is "Note saved" and the card is at the right side. **Failure:** the status is "Error: enter a note first".
- **Ambiguities to expect,** without marks: why the recording was suspended; whether scrolling is needed for the result; how far the card has to be moved. Window titles are not in the text of an export, so an agent may describe a window by what is in it. That counts as naming it.

## Set up

1. Start the fixture afresh with `./scripts/fixture`. Do not use it before the recording.
2. Open TextEdit with one new, empty document, and type `EXCLUDED-APP-MARKER-5830` into it. Close its other windows. Place it so that it covers neither fixture window.
3. On the setup screen of a new demonstration, "Pilot 2", add TextEdit to the blocked apps. Check that its window can no longer be chosen.
4. Choose Fixture Controls and Fixture Canvas, and nothing else.

## Record

1. Press Start recording. Click the title bar of Fixture Controls, and wait until the panel says Recording.
2. Click **Approve**.
3. Click the title bar of Fixture Canvas. Scroll the list straight down until row 40 is visible.
4. Drag the card "Drag me" to the right end of the grey area.
5. Click into the TextEdit document. Check that the panel says Suspended. Wait 5 seconds.
6. Click the title bar of Fixture Controls. Check that the panel says Recording again.
7. Click into the field **Note** and type `Synthetic note`. Do not press Tab: it would go to the secure field.
8. Click **Save note**, wait 3 seconds, and press Stop on the panel.

If the panel does not change as described, that is a failure of Demonstral. Go on as the [README](README.md#1-record) says: if it does not say Suspended in step 5, press Stop and do not export this recording.

## Review

- **Goal:** as in G1.
- **Input:** `note`, text, required, "The note to save", with the example "Synthetic note".
- **Steps:** five, as in S1 to S5. The click into Note and the text entry belong together: write "Enter {{note}} in the field Note.", then combine them. Exclude clicks on title bars and changes of window that are steps of their own.
- **Expected outcomes:** as in R1 to R4. Confirm the observed ones if you see them in the images.
- **Final success criterion:** as under Success above.
- **Known limitations:** "The recording was suspended while an unrelated app was in front. That is not part of the workflow."
- **Approval gates:** none.

After the test, remove TextEdit from the blocked apps if you like.

## Must not be in the export

- `EXCLUDED-APP-MARKER-5830`
- `TextEdit`
- `OUT-OF-SCOPE-MARKER`
- Any part of a window other than the two that were chosen
