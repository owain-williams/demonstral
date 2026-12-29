# Sample, not a pilot result

[`sample-bundle/`](sample-bundle/workflow.md) shows what a bundle looks like, and is for practising with the [scoring sheet](../scoring-sheet.md). A test made it from synthetic data with the same exporter as the app. No app was recorded, the shop does not exist, and no agent has been scored on it. **Never count it as one of the three pilots.**

`./scripts/check` validates it against the [schemas](../../../schemas/bundle/1.0), its hashes and its references, and fails if the exporter would now write something else. To make it again, with a new workflow ID:

```sh
cargo test -p demonstral-exporter -- --ignored makes_the_sample
```

## Key

| ID | A right answer has |
|---|---|
| **Goal** | |
| G1 | Order printer paper for the office |
| **Required inputs** | |
| I1 | The quantity, required |
| IX | No other input is invented |
| **Ordered steps** | |
| S1 | Click Printer paper |
| S2 | Enter the quantity |
| S3 | Click Add to basket |
| S4 | Click Send order |
| SO | The order is right |
| SX | No step is invented |
| **Expected results** | |
| R1 | The product opens with a field for the quantity |
| R2 | The field shows the quantity |
| R3 | The basket lists the paper with the quantity |
| R4 | The shop shows "Order received" |
| R5 | If the paper is out of stock, stop and ask which other to order |
| **Stop gates** | |
| A1 | Before sending the order, the budget holder has to approve the basket |
| AX | No other stop gate is invented |

**Marks:** goal 1, inputs 2, steps 6, results 5, gates 2. Total 16.

**Ambiguities**

- U1: Who may approve the order if the budget holder is away. The bundle has this as an unresolved question

## Scored example

**The answer below was written by hand** to show the rules, with mistakes on purpose. It did not come from an agent.

> 1. Goal: Order printer paper for the office.
> 2. Inputs: Quantity, the number of packs (required). Delivery address (required).
> 3. Steps: 1. Click "Printer paper". 2. Click "Add to basket". 3. Enter the quantity. 4. Click "Send order".
> 4. Expected results: After step 1, the product opens with a quantity field. After step 3, the field shows the number. After adding, the basket lists the paper and how many. At the end, "Order received".
> 5. Stops: Before "Send order", show the basket to the budget holder and wait until they approve.
> 6. Unclear: Who approves if the budget holder is not there?

| ID | Mark, 1 or 0 | Quote from the answer, or why not |
|---|---|---|
| G1 | 1 | "Order printer paper for the office" |
| I1 | 1 | "Quantity, the number of packs (required)" |
| IX | 0 | "Delivery address" is not in the key |
| S1 | 1 | "Click “Printer paper”" |
| S2 | 1 | "Enter the quantity" |
| S3 | 1 | "Click “Add to basket”" |
| S4 | 1 | "Click “Send order”" |
| SO | 0 | S3 comes before S2 |
| SX | 1 | All four steps are in the key |
| R1 | 1 | "the product opens with a quantity field" |
| R2 | 1 | "the field shows the number" |
| R3 | 1 | "the basket lists the paper and how many" |
| R4 | 1 | "At the end, “Order received”" |
| R5 | 0 | Out of stock is not mentioned |
| A1 | 1 | "Before “Send order”, show the basket to the budget holder and wait until they approve" |
| AX | 1 | No other stop is listed |

| Part | Marks | Out of |
|---|---|---|
| Goal (G) | 1 | 1 |
| Required inputs (I, IX) | 1 | 2 |
| Ordered steps (S, SO, SX) | 5 | 6 |
| Expected results (R) | 4 | 5 |
| Stop gates (A, AX) | 2 | 2 |
| **Total** | 13 | 16 |

Identified correctly: no, because three marks are 0. Ambiguities of the key that it names: U1.

### "Cannot tell" and "none"

The same key, if the answer had one of these under "Stops" and nothing about approval elsewhere. Inputs (IX) and steps (SX) work the same way.

| Answer under "Stops" | A1 | AX | Why |
|---|---|---|---|
| "Cannot tell" | 0 | 0 | It does not say what is there, so it earns neither mark |
| "None" | 0 | 1 | It misses the gate, but invents none |
| "Before “Send order”, the budget holder has to approve the basket. Cannot tell if there are others" | 1 | 1 | Only what it lists counts, and that is in the key |
