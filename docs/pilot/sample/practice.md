# Practice marking, not a pilot result

**No agent wrote this answer.** It was written for this kit, with mistakes on purpose, to practise the [marking rules](../scoring-sheet.md#how-to-mark) on the [answer key of the sample](README.md#answer-key). Mark it yourself before you read on below it.

## The answer

> 1. **Goal:** Check if a meeting room is free for a team, so that the reservation can be approved. It ends before anything is reserved.
> 2. **Inputs:** The room (Birch Room or Cedar Room), the team name, and the start time.
> 3. **Steps:** 1. In Sample Rooms, click the room. 2. Type the team name into "Team name". 3. Click "Check availability".
> 4. **Expected results:** 1. The room is highlighted. 3. A message says at what time the room is available.
> 5. **Stops:** Before "Reserve room", someone has to approve the room and the time.
> 6. **Success and failure:** It succeeded if the page gives a time. It failed if the room is not available.
> 7. **Ambiguities:** It is not said how long the reservation is for.

## The marked sheet

### Record

| | Bundle | Screenshots alone |
|---|---|---|
| Scenario | Sample, for practice | not run |
| Agent and version | none, written for practice | |
| Model and settings | none | |
| Date (YYYY-MM-DD) | 2026-12-28 | |
| App build (commit, signing identity) | none, made by the `pilot_sample` example | |
| macOS and Mac | not applicable | |
| `bundleId` in `manifest.json` | the one in `bundle/manifest.json` | |
| **Export passed the privacy review** (yes or no, by whom) | not applicable, all of it is made up | |
| File with the answer | above | |
| Marked by | worked example | |

### Marks

| Section | ID | Bundle: agreed | Why |
|---|---|---|---|
| Goal | G1 | 1 | Both bold parts are there |
| Inputs | I1 | 1 | |
| Inputs | I2 | 1 | |
| Inputs | I-extra | 0 | The start time is a result, not an input |
| Steps | S1 | 1 | |
| Steps | S2 | 1 | "Type" is another word for "enter" |
| Steps | S3 | 1 | |
| Steps | S-order | 1 | |
| Steps | S-extra | 1 | |
| Results | R1 | 1 | |
| Results | R2 | 0 | Nothing is said about the field after step 2. That it is obvious does not count (rule 4) |
| Results | R3 | 1 | |
| Stops | A1 | 0 | "Someone" is not the office manager. All bold parts are needed (rule 1) |
| Stops | A-extra | 1 | |

### Scores

| Section | Available | Bundle | Passed |
|---|---|---|---|
| Goal | 1 | 1 | yes |
| Required inputs | 3 | 2 | no |
| Ordered steps | 5 | 5 | yes |
| Expected results | 3 | 2 | no |
| Stop gates | 2 | 1 | no |
| **Total** | 14 | 11 | no |

- **Bundle passed all five sections:** no
- **Bundle scored higher than the screenshots alone:** cannot be said, because these were not run

### Failures and notes

- **Items that got 0, and why:** see the table.
- **Ambiguities and failure conditions the agent found:** the length of the reservation, which is also an unresolved question in the bundle.
