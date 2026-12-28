# Pilot kit

Everything a person needs to run the three pilots in the same way, and to compare a structured bundle with its screenshots alone.

**No pilot has been run yet.** The [sample](sample/README.md) is not a pilot result.

| File | Use |
|---|---|
| [`scenario-1-browser.md`](scenario-1-browser.md) | Two clicks on a public web page, with a wait between them |
| [`scenario-2-fixture-windows.md`](scenario-2-fixture-windows.md) | Two windows of the fixture app, with an excluded app in between |
| [`scenario-3-appointment.md`](scenario-3-appointment.md) | A made-up appointment, with a pause and a stop gate |
| [`prompt-bundle.md`](prompt-bundle.md), [`prompt-screenshots.md`](prompt-screenshots.md) | The two fixed prompts for the agent |
| [`scoring-sheet.md`](scoring-sheet.md) | The marking rules, and the sheet to copy for each scenario |
| [`sample/`](sample/README.md) | A made-up bundle with a marked practice sheet, to learn the marking on |

## Rules

- **No real personal data.** Use only the pages, fixture windows and made-up values that a scenario names. Never record an account, a name, a message, a password or a card number, not even your own.
- **No payments and no bookings.** Nothing in a scenario costs money. If anything asks for payment details, press Stop and delete the recording.
- **You share the bundle, not Demonstral.** Demonstral never sends anything. Giving files to an agent is your own action, and they then leave your Mac if the agent runs elsewhere. Do it only after the export has passed the [privacy review](#3-review-the-export-for-privacy).
- **Explain nothing to the agent.** It gets one prompt and one set of files. Do not answer its questions about the workflow.
- **Record what happens.** Failures count as results. Do not repeat a run to get a better score. [Record](#1-record) says when a recording may be made again.

## Before you start

- Build and open the signed app with `./scripts/bundle`, as in the [main README](../../README.md#build-and-open-the-app), and note the commit from `git rev-parse --short HEAD` and the signing identity.
- Check that the app can do what the scenario needs. On 28 December 2026, recording could do this:

    | Scenario | Needs | In the app |
    |---|---|---|
    | 1 | Single clicks in one window | Yes, tested only with a stand-in for macOS |
    | 2 | Several windows in one recording, scrolls and drags | **No.** Do not run it until the main README says that these are recorded |
    | 3 | Single clicks and pop-up menus in one window, pause, a step added by hand | Yes, tested only with a stand-in for macOS |

- Read the scenario and its answer key to the end. The key is fixed before the recording: it is what you intend to show.
- Mark the [practice answer](sample/practice.md) yourself first, and compare.
- Find a second person to mark independently, if you can.

## Run a scenario

### 1. Record

Follow "Set up" and "Record" in the scenario. If something else happens than it describes, what to do depends on the cause:

| Cause | Example | What to do |
|---|---|---|
| **You or the surroundings** | A wrong click, a notification, a changed page | Delete the recording and start again |
| **Demonstral,** and something that should not be recorded may have been | The panel does not say Suspended or Paused when it should | Press Stop, and do not export or share this recording. Note the failure, delete the recording, and start again once. If it happens again, stop: the scenario has failed |
| **Demonstral,** in any other way | A step or an image is missing, or recording does not resume | Note the failure and go on with this recording if every step of the answer key can still be carried out. A missing step may be added by hand, which the export then says. Otherwise start again once, as above |

If you cannot tell, treat it as a failure of Demonstral.

**Note every attempt on the sheet,** under "Recording, review or export", also those you delete: what happened, the cause, and whether you went on or started again. Describe it without copying anything private. Start again only for these reasons, and never after an agent has seen anything.

### 2. Review and export

1. Follow "Review" in the scenario. Write the text in your own words where it does not give any, and only what the scenario says.
2. Do not put text on the screenshots. It would be in the screenshots-only set too.
3. Check that everything in the answer key can be found in the generated guide. If not, correct the review. Never change the key to fit.
4. Export as a **Folder**, to a place outside this repository.

### 3. Review the export for privacy

Do this with the exported folder, not in the app:

1. Read all of `workflow.md`, and open every image in `screenshots`.
2. Look for the texts that the scenario lists under "Must not be in the export". This finds them in the text files; look for them in the images yourself:

    ```sh
    grep -rF "TEXT TO LOOK FOR" path/to/exported-folder
    ```

3. The export **passes** if there is no such text, no real personal data, and nothing from another window. Write the result on the sheet.

If it does not pass, stop. Do not give it to an agent. Record the failure on the sheet, with the scores left empty, but describe what was found without copying it.

### 4. Prepare the two sets

The agent must not find the answer key, so use new folders outside this repository. In the Terminal, with your own paths in the first two lines:

```sh
bundle="$HOME/Desktop/exported-folder"
runs="$HOME/Desktop/pilot-runs/scenario-1"

mkdir -p "$runs/bundle" "$runs/screenshots/material"
cp -R "$bundle" "$runs/bundle/material"
cp "$bundle"/screenshots/*.png "$runs/screenshots/material/"

diff -r "$bundle" "$runs/bundle/material" && echo "Bundle: same"
diff -r "$bundle/screenshots" "$runs/screenshots/material" && echo "Screenshots: same"
```

Use a new `runs` folder every time. The commands must print both "same" lines.

The screenshots-only set has the image files of the bundle and nothing else. **Do not rename them, add captions or add any other file.** Their names, such as `step-003-before.png`, stay as they are: they give the order, which is what someone sending a set of screenshots would also give. An image that several steps share is there once, and steps without an image leave a gap in the numbers. That is part of what is being compared.

### 5. Ask the agent

Do this twice, once for each set, with the same agent, model and settings:

1. Start a new conversation with nothing in its memory about Demonstral or the pilots. Turn off web access if possible.
2. Give it only the `material` folder of that set. For an agent that works in a folder, open the folder that contains `material`. For one that takes uploads, upload every file of `material`; if it cannot take them all, use another agent.
3. Send everything below the line in [`prompt-bundle.md`](prompt-bundle.md) or [`prompt-screenshots.md`](prompt-screenshots.md), unchanged.
4. Save the first complete answer, word for word. If the agent asks something, reply only "Answer with what you have."

An answer that breaks off, or an agent that cannot open the files, is a failure to record. You may then try once more, and record both.

### 6. Mark

Copy [`scoring-sheet.md`](scoring-sheet.md) and fill it in. Keep the two answers with it.
