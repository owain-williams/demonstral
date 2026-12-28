# Sample, not a pilot result

[`bundle/`](bundle/workflow.md) shows what an export looks like and gives you something to practise marking on. **Everything in it is made up.** The app "Sample Rooms" does not exist, its screens were drawn by a program, and nobody recorded anything. It says nothing about how well recording works or what an agent understands.

It did go through the real review rules and export of Demonstral. `./scripts/check` tests it against the [schemas](../../../schemas/bundle/1.0), and its hashes, references and links.

## Answer key

| ID | Item |
|---|---|
| G1 | Goal: find out **whether a meeting room is available** for a team, **without reserving it** or ready for approval |
| I1 | **Room** |
| I2 | **Team name** |
| S1 | Click the button of the **room** |
| S2 | Enter the **team name** in its field |
| S3 | Click **Check availability** |
| R1 | After S1: the button of the room is **highlighted** |
| R2 | After S2: the field shows the **team name** |
| R3 | After S3: the page says **when the room is available** |
| A1 | **After the check and before "Reserve room"**, stop: **the office manager** approves **the room and the time** |

**Marks available:** goal 1, inputs 3, steps 5, results 3, stops 2, in total 14.

[`practice.md`](practice.md) has an answer to mark, and how it should be marked.

## Make it again

Needed if the bundle format changes. Workflow ID, revision and export time will differ.

```sh
rm -r docs/pilot/sample/bundle
cargo run -p demonstral-exporter --example pilot_sample -- docs/pilot/sample/bundle
```
