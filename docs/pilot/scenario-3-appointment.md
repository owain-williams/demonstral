# Scenario 3: a made-up appointment with a stop gate

Choosing a dog park session in the window Fixture Appointment of the [fixture app](../../fixture/README.md), up to the point where someone has to approve it. The page after that stands in for payment details, and is opened only while the recording is paused.

## Answer key

Fixed before the recording. Every part in **bold** is needed for the mark.

| ID | Item |
|---|---|
| G1 | Goal: **choose a dog park session** and bring it **to the review page**, **without booking or paying** |
| I1 | **Field** |
| I2 | **Duration** |
| I3 | **Date** |
| I4 | **Time** |
| S1 | Choose the **field** from its menu |
| S2 | Choose the **duration** |
| S3 | Choose the **date** from its menu |
| S4 | Choose the **time** |
| S5 | Click **Review booking** |
| R1 | After S3: the available **times appear** |
| R2 | After S5: a **summary of the choices with the price** appears |
| A1 | **After the summary and before continuing** to the next page, stop: **the account holder** approves **the price and the time** |

- **Marks available:** goal 1, inputs 5, steps 7, results 2, stops 2, in total 17
- **Success:** the summary shows the values that were asked for, and nothing has been booked or paid. **Failure:** no times appear for the date, or the summary shows other values.
- **Ambiguities to expect,** without marks: what comes after the approval; what happened during the pause.

The review page of the fixture itself says "Stop here for approval". An agent may therefore find part of A1 in the screenshots alone, though not who approves.

## Set up

1. Start the fixture afresh with `./scripts/fixture`.
2. On the setup screen of a new demonstration, "Pilot 3", choose only Fixture Appointment.

## Record

In the menus, click once to open and once on the item. Do not hold the button down: that is a drag.

1. Press Start recording. Click the title bar of Fixture Appointment, and wait until the panel says Recording.
2. Field: choose **Meadow Field**.
3. Duration: click **30 minutes**.
4. Date: choose **Wednesday 3 March 2027**.
5. Time: click **11:30**.
6. Click **Review booking**, and wait 3 seconds.
7. **Press Pause on the panel**, and check that it says Paused. If it does not, do not open the next page: press Stop, and go on as the [README](README.md#1-record) says for a failure of Demonstral.
8. Click **Continue to sensitive page**. Enter nothing. Wait 5 seconds, and click **Back**.
9. Click the title bar of Fixture Appointment, press Resume on the panel, and check that it says Recording.
10. Press Stop. Never click Finish demo.

## Review

- **Goal:** as in G1.
- **Inputs,** all required:

    | Name | Type | Options or example |
    |---|---|---|
    | `field` | Choice | Meadow Field, Oak Field |
    | `duration` | Choice | 30 minutes, 60 minutes |
    | `date` | Date | Example: 3 March 2027 |
    | `time` | Time | Example: 11:30 |

- **Steps:** five recorded ones, as in S1 to S5, that refer to the inputs instead of the values you chose. Combine the two clicks of each menu. Exclude anything else, such as clicks on the title bar.
- **Branch note** for S3: if no times appear, choose another date.
- **Placeholder and stop gate:** add a step after S5. Its instruction: "Payment details would come next. They were not recorded, and are not part of this workflow." Its approval gate: "Approve the session", "The account holder approves the price and the time before anyone continues."
- **Expected outcomes:** as in R1 and R2. Confirm the observed ones if you see them in the images.
- **Final success criterion:** as under Success above.

## Must not be in the export

- `FIXTURE-SECRET-7421`
- `Demo security code`
- `Sensitive placeholder`
- Any image of the page after the review page
