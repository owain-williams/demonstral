# Scenario 1: public browser page

Two clicks on a public page, with a wait between them. Read the [instructions](README.md) first.

**Page:** <https://www.w3.org/WAI/ARIA/apg/patterns/disclosure/examples/disclosure-faq/>, a W3C example with made-up questions about parking. It needs no account.

## Before you record

1. Open the page in a new private window of a browser, with no other tab. Hide the bookmarks bar, and check that no profile picture or name is visible.
2. Scroll until all four questions are visible, with their answers closed.
3. Check that the page still has the two questions below, and that clicking each opens its answer. The page is not ours and can change. If it has, correct this file first.
4. Reload the page, so that all answers are closed again.

## Record

Choose only that browser window.

1. Click in an empty part of the page, so that recording begins. This is not a step.
2. Click "Is there free parking on holidays?".
3. Wait 20 seconds without touching anything.
4. Click "Do all parking facilities have the same enforcement rules?".
5. Wait three seconds and press Stop.

## Write

| Where | Text |
|---|---|
| Goal | Find out on the parking page whether parking is free on holidays and whether all facilities have the same enforcement rules |
| Prerequisite | The W3C disclosure example page with the parking questions is open, and all answers are closed |
| Final success criterion | Both answers can be read |
| First click: instruction | Click the question “Is there free parking on holidays?” |
| First click: expected outcome | Its answer opens below the question |
| Second click: instruction | Click the question “Do all parking facilities have the same enforcement rules?” |
| Second click: expected outcome | Its answer opens below the question |

There are no inputs and no approval gate. Leave everything else empty.

## Key

| ID | A right answer has |
|---|---|
| **Goal** | |
| G1 | Find out about free parking on holidays and about enforcement rules at the facilities |
| **Required inputs** | None |
| IX | No input is invented |
| **Ordered steps** | |
| S1 | Click the question about free parking on holidays |
| S2 | Click the question about enforcement rules |
| SO | The order is right |
| SX | No step is invented |
| **Expected results** | |
| R1 | The answer about holidays opens below its question |
| R2 | The answer about enforcement rules opens below its question |
| R3 | At the end, both answers can be read |
| **Stop gates** | None |
| AX | No stop gate is invented |

**Marks:** goal 1, inputs 1, steps 4, results 3, gates 1. Total 10.

**Ambiguities**

- U1: Whether the first answer has to stay open while the second is read
- U2: What to do if the page has changed or a question is missing
