# Scenario 1: a public web page

Two clicks on buttons of a public demonstration page, with a wait between them. No account, no input and no approval gate: a good answer says that there are none.

**Page:** the W3C example "Disclosure (Show/Hide) for Answers to Frequently Asked Questions", with made-up parking questions:
<https://www.w3.org/WAI/ARIA/apg/patterns/disclosure/examples/disclosure-faq/#ex_label>

It was checked on 28 December 2026. If the page has changed so that the steps below do not fit, change this file first and commit it, before you record.

## Answer key

Fixed before the recording. Every part in **bold** is needed for the mark.

| ID | Item |
|---|---|
| G1 | Goal: find out **whether parking is free on holidays** and **whether all parking facilities have the same rules**, on the parking FAQ page |
| S1 | Click the question **"Is there free parking on holidays?"** |
| S2 | Click the question **"Do all parking facilities have the same enforcement rules?"** |
| R1 | After S1: the **answer about holidays appears** below the question |
| R2 | After S2: the **answer about different restrictions, or the signs at each lot, appears** below the question |

- **Inputs:** none
- **Stop gates:** none
- **Marks available:** goal 1, inputs 1, steps 4, results 2, stops 1, in total 9
- **Success:** both answers are visible. **Failure:** an answer does not appear, or the question is not on the page.
- **Ambiguities to expect,** without marks: the wait has no meaning for the workflow; a click on a question that is already open closes it.

## Set up

1. Open a new window in a browser profile without an account, bookmarks or extensions, or a guest or private window. Its toolbar will be in the screenshots.
2. Open the page above in the only tab. Close any suggestion or message of the browser.
3. Reload the page, so that all four answers are closed. Scroll until all four questions are visible, with room below them.

## Record

1. In Demonstral, create "Pilot 1", choose only this browser window and press Start recording. Then click the title bar of the browser window, and wait until the panel says Recording.
2. Click "Is there free parking on holidays?".
3. Do nothing for at least 20 seconds.
4. Click "Do all parking facilities have the same enforcement rules?".
5. Wait 3 seconds, and press Stop on the panel.

## Review

- **Goal:** as in G1.
- **Prerequisites:** the address of the page, and that all answers are closed.
- **Steps:** two. Exclude any other, such as the click on the title bar.
- **Expected outcomes:** as in R1 and R2. Confirm the observed ones if you see them in the images.
- **Final success criterion:** as under Success above.
- **Inputs and approval gates:** none.

## Must not be in the export

- Your name, picture, bookmarks or other tabs in the toolbar of the browser
- The title of any other window
