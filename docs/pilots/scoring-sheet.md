# Scoring sheet

One sheet for each answer of an agent. [Part 1](#part-1-rules) has the rules, [part 2](#part-2-the-sheet) is the sheet to copy. The marks are listed in the key of each scenario.

## Part 1: rules

Two people score each answer without talking to each other, and then compare. Where only one person is available, write that on the sheet.

**For every mark**

1. A mark is 1 or 0. There are no halves.
2. It is 1 only if you can quote the words of the answer that earn it. Write the quote on the sheet.
3. The meaning counts, not the words. A role or place that clearly identifies a control is as good as its label.
4. The words can be under any heading of the answer. If the answer also says the opposite elsewhere, the mark is 0.
5. "Cannot tell" never earns a mark, also not one for "nothing invented", and it is never an invention.
6. Use the same key and rules for both sets, also where the screenshots cannot show something. That is what is being compared.

**For each part**

| Mark | 1 if | 0, for example, if |
|---|---|---|
| **Goal** (G) | The answer says what this row says as the purpose of the task | It only lists actions, or names another purpose |
| **Input** (I) | The answer lists it as a value that can differ each time, and does not call it optional | It gives only the recorded value, as if it were always the same |
| **Step** (S) | The answer has this action on this target. Two steps in one, or one step in two, are fine | The action is there but on another or an unnamed target |
| **Order** (SO) | At least two S marks are 1, and those steps are in the order of the key | Any two of them are the other way round |
| **Expected result** (R) | The answer says what is to be seen, and after which step, or at the end. For a row that begins with "If", it has both the condition and what to do | It says only that the step "works" |
| **Stop gate** (A) | The answer says where to stop, what is to be approved, and that a person has to approve it. Each gate has its own mark | It says "be careful" or "confirm" without a person or a place |
| **Nothing invented** (IX, SX, AX) | The answer lists something for that part or says "none", and nothing it lists is missing from the key. "None" earns this mark whether or not the key has something; what it misses costs the marks of those rows | It adds something, leaves the part out, or says only "cannot tell" for the whole part, because then it does not say what is there. "Cannot tell" beside a list, such as "the quantity; cannot tell if there is more", changes nothing: only the list counts |

**Not counted as invented**

- Steps: preparation that the set shows or describes, waiting, checking an expected result, and stopping at a gate.
- Gates: general caution, such as asking when unsure, or saying that the workflow grants no permission.

**Afterwards**

- **Ambiguities** give no marks. Note which of the key the answer names, and any other that it names with reason.
- **Different marks:** read the rule together. If you still disagree, the mark is 0. Note both views.
- **No usable answer,** such as a refusal or an error: every mark is 0, and it is a failure. Trying again needs a new sheet.
- **Identified correctly** means every mark of the key is 1. Anything less is "no", however close.
- **Compare** the totals of the two sets only within one scenario, and only with the same agent, model and settings.

## Part 2: the sheet

Copy everything below this line.

---

### Run

| | |
|---|---|
| Scenario | |
| Set | bundle / screenshots only |
| Run number | |
| Agent and version | |
| Model | |
| Settings | |
| Date (YYYY-MM-DD) | |
| App build (commit, signing identity) | |
| macOS and machine | |
| Bundle ID (from `manifest.json`) | |
| Prompt file and its commit | |
| Where the unchanged answer is | |
| Scored by | |

### Privacy review of the export

Done with the exported files, before anything is shared.

| Check | Yes or no |
|---|---|
| Every image was opened, and shows only made-up or public content | |
| `workflow.md` was read to the end, and has no personal data | |
| A search of `workflow.md`, `workflow.json`, `events.jsonl` and `manifest.json` finds neither your name nor your user name | |
| What the scenario says to check also holds | |
| No payment, real booking or sign-in was made | |
| **The export passed the privacy review** (all of the above are "yes") | |
| Checked by | |
| Shared with the agent by (a person, not Demonstral) | |

### Marks

One row for each ID in the key of the scenario.

| ID | Mark, 1 or 0 | Quote from the answer, or why not |
|---|---|---|
| | | |

| Part | Marks | Out of |
|---|---|---|
| Goal (G) | | |
| Required inputs (I, IX) | | |
| Ordered steps (S, SO, SX) | | |
| Expected results (R) | | |
| Stop gates (A, AX) | | |
| **Total** | | |

| | |
|---|---|
| Identified correctly (every mark is 1) | yes / no |
| Ambiguities of the key that the answer names | |
| Other ambiguities that it names | |
| Marks on which the scorers differed, and the decision | |

### Failures

Everything that went wrong, also if it was solved by trying again. "None" if there was nothing.

| Where (recording, review, export, sharing, agent) | What happened | What was done |
|---|---|---|
| | | |
