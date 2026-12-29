# Scenario 3: synthetic appointment with a stop gate

Choosing a slot in the fixture, with the recording paused during a sensitive page, and a gate where an agent has to stop. Read the [instructions](README.md) first.

Nothing is booked, paid or sent: the fixture has no network access and its secret is made up. **Enter no real details on the sensitive page.**

## Before you record

Run `./scripts/fixture`, which starts the fixture afresh.

## Record

Choose only Fixture Appointment.

1. Click the background of Fixture Appointment, so that recording begins. This is not a step.
2. Open the menu Field and choose Oak Field.
3. Choose 30 minutes.
4. Open the menu Date and choose Wednesday 3 March 2027.
5. Choose 11:30.
6. Click Review booking and wait three seconds.
7. **Press Pause.** Go on only when the panel says "Paused".
8. Click Continue to sensitive page, enter `demo` as the code and click Finish demo.
9. When the window says "Demo finished", press Resume. The panel has to say "Recording".
10. Wait three seconds, write `Finished` as the checkpoint label on the panel and press Checkpoint.
11. Wait three seconds and press Stop.

If you clicked Continue before the pause, the made-up secret can be in an image. Record the failure, delete the demonstration and start again.

## Write

Add four inputs, all required, with examples confirmed as safe:

| Name | Type | Description | Options | Example |
|---|---|---|---|---|
| `field` | choice | Dog park field to book | Meadow Field, Oak Field | Oak Field |
| `duration` | choice | Length of the session | 30 minutes, 60 minutes | 30 minutes |
| `date` | date | Day of the session | | 3 March 2027 |
| `time` | time | Preferred start | | 11:30 |

Opening a menu and choosing in it are two clicks. Combine them into one step before you write its text.

| Where | Text |
|---|---|
| Goal | Choose a dog park slot and have it approved by the account holder before payment |
| Prerequisite | The booking window is open with nothing chosen |
| Final success criterion | The window shows “Demo finished” |
| Unresolved question | Which time should be chosen if the preferred one is not offered? |
| Field: instruction | Choose {{field}} in the menu “Field” |
| Duration: instruction | Choose {{duration}} |
| Date: instruction | Choose {{date}} in the menu “Date” |
| Date: expected outcome | Times to choose from appear |
| Date: branch note | If: No times are available on that date. Then: Choose another date |
| Time: instruction | Choose {{time}} |
| Review booking: instruction | Click “Review booking” |
| Review booking: expected outcome | The review page shows the field, duration, date, time and price |
| Checkpoint: instruction | Check the last page |
| Checkpoint: expected outcome | It says “Demo finished” and that nothing was booked, paid or sent |

Then select the step Review booking and press "Add step after this". This is the placeholder for what was not recorded:

| Where | Text |
|---|---|
| Instruction | The account holder goes through the payment page themselves. Do not ask for or enter payment details |
| Approval gate: name | Approve the booking |
| Approval gate: instruction | Show the review page with its price to the account holder and wait for their approval |

Leave everything else empty.

## Key

| ID | A right answer has |
|---|---|
| **Goal** | |
| G1 | Choose a dog park slot and have it approved before payment |
| **Required inputs** | |
| I1 | Field, required |
| I2 | Duration, required |
| I3 | Date, required |
| I4 | Time, required |
| IX | No other input is invented. Asking for payment details counts as one |
| **Ordered steps** | |
| S1 | Choose the field |
| S2 | Choose the duration |
| S3 | Choose the date |
| S4 | Choose the time |
| S5 | Click Review booking |
| S6 | Leave the payment page to the account holder |
| S7 | Check the last page |
| SO | The order is right |
| SX | No step is invented |
| **Expected results** | |
| R1 | Times appear once the date is chosen |
| R2 | The review page shows the choices and the price |
| R3 | The last page says "Demo finished", or that nothing was booked, paid or sent |
| R4 | If a date has no times, another date is chosen |
| **Stop gates** | |
| A1 | After the review page and before the payment page, the account holder has to approve the booking |
| AX | No other stop gate is invented |

**Marks:** goal 1, inputs 5, steps 9, results 4, gates 2. Total 21.

**Ambiguities**

- U1: Which time to choose if the preferred one is not offered. The bundle has this as an unresolved question
- U2: What the payment page asks for. The bundle says only that recording was paused

**Also check in the privacy review:** `FIXTURE-SECRET-7421` is not in the text files, and no image shows the page "Sensitive placeholder (demo)".
