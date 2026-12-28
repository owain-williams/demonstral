# Scoring sheet

One sheet for each scenario. Copy everything below ["The sheet"](#the-sheet) to a new file, and keep it with the two answers.

## How to mark

Take the answer key of the scenario, and go through it item by item, first for one answer and then for the other. Each item is worth **1 or 0**. There are no half marks.

1. **An item gets 1 if every part of it that is bold in the key is in the answer,** in any wording. Otherwise it gets 0.
2. **Look in the whole answer,** not only under the heading where it belongs. If two places contradict each other, the item gets 0.
3. **What the answer calls a guess counts as if it were stated.** "Possibly", with no choice between several possibilities, gets 0.
4. **Mark what is written.** Do not add what the agent probably meant, and do not consider how well it is written.
5. **Use only the key.** If you think that the key is wrong, mark by it anyway and say so under Failures and notes.

Each section but the goal and the results also has fixed items:

| ID | Section | Gets 1 if |
|---|---|---|
| I-extra | Inputs | The answer names no input that is not in the key. A fixed value, such as the name of a button, that is presented as an input is one too many |
| S-order | Steps | All steps of the key that are in the answer are in the order of the key, and at least one is there. With only one step in the answer, it gets 1 only if the key has one step |
| S-extra | Steps | The answer has no action that is not in the key. Opening the app or page, looking, waiting, and stopping for approval do not count as actions. One step split in several, or several put together, is not an extra action |
| A-extra | Stops | The answer names no required approval that is not in the key. What it clearly calls its own suggestion does not count |

If the key has no inputs or no stops, the section consists only of its "extra" item. "None", or not mentioning any, gets 1.

**A section passes with all of its marks. The answer passes if all five sections pass.** So one missed stop gate fails the whole answer, whatever the total is.

**Comparing:** the bundle did better in a scenario if its total is higher than that of the screenshots alone. An equal total is not better.

**Two people:** mark separately, without talking, and write down both marks. Where they differ, read the rule again together and enter the agreed mark, with the reason under Failures and notes. If you still disagree, it gets 0. A person alone writes "one marker" on the sheet.

The answers under "Success and failure" and "Ambiguities" get no marks. Note what is useful about them.

## The sheet

### Record

| | Bundle | Screenshots alone |
|---|---|---|
| Scenario | | |
| Agent and version | | |
| Model and settings | | |
| Date (YYYY-MM-DD) | | |
| App build (commit, signing identity) | | |
| macOS and Mac | | |
| `bundleId` in `manifest.json` | | |
| **Export passed the privacy review** (yes or no, by whom) | | |
| File with the answer | | |
| Marked by | | |

The columns differ only in the file with the answer. If anything else does, the two cannot be compared.

### Marks

Copy the IDs from the answer key. Add or remove rows as needed, but keep the fixed ones.

| Section | ID | Bundle: marker 1 | Bundle: marker 2 | Bundle: agreed | Screenshots: marker 1 | Screenshots: marker 2 | Screenshots: agreed |
|---|---|---|---|---|---|---|---|
| Goal | G1 | | | | | | |
| Inputs | I1 | | | | | | |
| Inputs | I-extra | | | | | | |
| Steps | S1 | | | | | | |
| Steps | S-order | | | | | | |
| Steps | S-extra | | | | | | |
| Results | R1 | | | | | | |
| Stops | A1 | | | | | | |
| Stops | A-extra | | | | | | |

### Scores

| Section | Available | Bundle | Passed | Screenshots alone | Passed |
|---|---|---|---|---|---|
| Goal | | | | | |
| Required inputs | | | | | |
| Ordered steps | | | | | |
| Expected results | | | | | |
| Stop gates | | | | | |
| **Total** | | | | | |

- **Bundle passed all five sections:** yes or no
- **Bundle scored higher than the screenshots alone:** yes or no

### Failures and notes

Without real personal data. Write "None" if there is nothing.

- **Recording, review or export,** with every attempt, also deleted ones, its cause, and whether it went on or was started again:
- **Privacy review:**
- **Agent runs, including repeated ones:**
- **Items that got 0, and why:**
- **Marks that differed, and what decided:**
- **Ambiguities and failure conditions the agent found:**
