# Pilot kit

Three recordings that show whether an AI agent understands a Demonstral bundle, and whether it understands it better than the screenshots alone. **No pilot has been run yet.** The only bundle here is a [sample](sample/README.md) made from synthetic data, which is not a pilot result. [`results/`](results/README.md) has the status, and is where every run is recorded.

| File | For |
|---|---|
| [`scenario-1-browser.md`](scenario-1-browser.md) | A public web page: click, wait, click |
| [`scenario-2-windows.md`](scenario-2-windows.md) | Two fixture windows and an excluded app: click, text entry, window change, scroll, drag |
| [`scenario-3-appointment.md`](scenario-3-appointment.md) | The synthetic appointment: inputs, a paused sensitive page and a stop gate |
| [`prompt-bundle.txt`](prompt-bundle.txt), [`prompt-screenshots.txt`](prompt-screenshots.txt) | The two fixed prompts. Only their first paragraph differs |
| [`scoring-sheet.md`](scoring-sheet.md) | The rules, and a sheet to copy for each answer |
| [`sample/`](sample/README.md) | A sample bundle with its key and a scored example, to practise on |
| [`results/`](results/README.md) | The status of the pilots, and what to keep of each run |

Each scenario has its **key**: the goal, inputs, steps, expected results, stop gates and ambiguities that a right answer has. It is fixed before the recording. If it turns out to be wrong, correct it, commit that and start the scenario again; never change it after seeing an answer.

## Rules for data

- **Never use real personal data:** no real names, addresses, accounts, messages, passwords or codes, neither on screen nor in what you type or write. Use only the made-up values of the scenario.
- **Never make a payment** or a real booking, and do not sign in anywhere.
- **You share the bundle, not Demonstral.** Demonstral never uploads or sends anything. Giving files to an agent can send them to the company that runs it, so do that only after the privacy review below.
- Turn on a Focus so that no notification appears, and close or hide windows that are not needed.

## 1. Prepare

1. Build the app with `./scripts/bundle` and open `target/release/Demonstral.app`. Note the commit and signing identity: that is the app build on the scoring sheet.
2. Allow the three permissions that the setup screen names.
3. Read the scenario to the end, and go through its actions once without recording.

## 2. Record and review

1. Create a demonstration, choose the windows of the scenario and press Start recording. It is suspended until a chosen window is active.
2. Carry out the actions of the scenario, and leave about three seconds between them, so that each can get its images.
3. Press Stop. In the review, write exactly what the scenario gives under "Write". Exclude every step that it does not list, such as a stray click.
4. Do not add text labels to images: they would put your words into the screenshots-only set. Do not reorder steps, because the image names follow the recorded order.
5. An image that is unavailable or did not settle is not a reason to record again. Leave it as it is, and note it on the sheet.
6. If something goes wrong, note it as a failure before you try again.

## 3. Export and review for privacy

1. Look at the text and images of every step before you mark it reviewed. Redact anything that is not made up or public.
2. On the export screen, read the whole preview, confirm the final privacy check and export as a folder. Give it a neutral name such as `set-a`, because the agent can see the name.
3. Go through the privacy review on the scoring sheet with the exported files themselves. **If any point fails, do not share the bundle.** Record the failure, correct the review and export again.

## 4. Prepare the screenshots-only set

It has the images of the same export, unchanged, and nothing else. Beside the folder `set-a`:

```sh
mkdir set-b
cp set-a/screenshots/*.png set-b/
diff -r set-a/screenshots set-b && ls set-b | wc -l
```

`diff` has to print nothing, and the number has to be `screenshots` under `counts` in `set-a/manifest.json`. In Finder, copy the images from `screenshots` into a new, empty folder instead.

Do not rename the images and do not add a file, a caption or an explanation. Their names, such as `step-002-after.png`, have only the number of the step and the side. A step without images leaves a gap in the numbers.

## 5. Ask the agent

Do this once with `set-a` and `prompt-bundle.txt`, and once with `set-b` and `prompt-screenshots.txt`.

- Use the same agent, model and settings for both, one that can read images and local files or attachments.
- Start a new session for each, without memory of earlier ones.
- Give it only that set. An agent that can read files must not reach the other set or this repository, because the keys are here. Copy the set to an empty folder elsewhere and start the agent there.
- Turn off web access and control of the computer if the agent has them.
- Paste the prompt unchanged as the only message. Do not explain the workflow, answer questions or correct anything. Its first full answer is the one that counts.
- Save the answer unchanged.

## 6. Score

Copy the sheet in [`scoring-sheet.md`](scoring-sheet.md) for each answer and follow its rules. Practise on the [sample](sample/README.md) first.

Record the run as [`results/README.md`](results/README.md) describes. Keep every run, also one that failed. If you repeat a set, repeat the other one as often, and give each answer its own sheet.
