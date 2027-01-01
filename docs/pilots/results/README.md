# Pilot results

**No pilot has been run.** No scenario has been recorded, and no agent has been asked or scored. The MVP is not complete.

Only runs that a person recorded with the app belong here. The [sample](../sample/README.md), automated tests and anything a coding agent made up or simulated do not.

## Status

| Scenario | Recorded and exported | Privacy review | Bundle: marks | Screenshots only: marks | Every mark of the bundle is 1 | Result |
|---|---|---|---|---|---|---|
| [1: browser](../scenario-1-browser.md) | not run | not run | not run, of 10 | not run, of 10 | not run | not run |
| [2: windows](../scenario-2-windows.md) | not run | not run | not run, of 17 | not run, of 17 | not run | not run |
| [3: appointment](../scenario-3-appointment.md) | not run | not run | not run, of 21 | not run, of 21 | not run | not run |

**Result** is `pass` only if the export passed validation and the privacy review, and every mark of the bundle is 1. The three pilots pass together only if, in addition, the bundle has more marks than the screenshots in at least one scenario.

## Before the first run

The pilots need an app build that a person has verified on a real Mac. Complete the [real-Mac checklist](../../real-mac-checklist.md) first, and use the same build. If the pilots are run earlier, say so under [Runs](#runs) and repeat them with the verified build before setting a result to `pass`.

## Keep every run

Give each attempt its own folder here, also one that failed. Never overwrite or remove an earlier one.

```text
scenario-1-run-1/
├── bundle/                 the exported folder, unchanged (set-a)
├── answer-bundle.md        the first full answer of the agent, unchanged
├── answer-screenshots.md
├── sheet-bundle.md         a copy of part 2 of the scoring sheet
└── sheet-screenshots.md
```

- **Never commit a bundle that failed the privacy review.** Commit only the sheet, with the failure described and nothing of what was found.
- **A bundle that passed the privacy review but fails validation** is kept unchanged as `bundle-invalid/` instead of `bundle/`. Put the validation error on the sheet and under [Defects](#defects). That run cannot pass, and the folder keeps its name after the fix: the repeat is a new run.
- The sheet names the prompt file and its commit. If a prompt was changed, the run does not count.
- If an answer contains your user name or another personal detail, replace only that with `[removed]` and say so on the sheet.
- The screenshots-only set is not kept, because it is the same as `screenshots` in the bundle.

Then run `./scripts/check`. It validates every `bundle` folder here against the schemas, its hashes and its references. It skips `bundle-invalid`, and fails if a run has a folder with any other name. It cannot tell whether a recording is real or whether marks are right.

## Runs

One row for each attempt, in the order in which they were made.

| Run | Date | App build | Agent, model and settings | Bundle | Screenshots only | What failed |
|---|---|---|---|---|---|---|
| None yet | | | | | | |

## Defects

When a run shows a fault in Demonstral, add it here, get it fixed and repeat the scenario as a new run. The marks of the earlier run stay as they are. Set the items of the real-Mac checklist that the fix could affect back to `not yet verified`.

| Found in run | What is wrong | Fixed in commit | Repeated as run |
|---|---|---|---|
| None yet | | | |

## When everything has passed

Set the MVP to complete in [`PRODUCT.md`](../../../PRODUCT.md#status) only if every item of the real-Mac checklist is `pass` and the three pilots pass together. Until then it stays "not complete".
