# Baseline of a long recording

Figures to compare one version of Demonstral with another on the same Mac. **They are a baseline, not a claim about the performance of the product**, and must not be published as one: the recording is synthetic, and macOS is replaced by a stand-in.

## Run it

```sh
./scripts/baseline
```

It takes about a minute after building, and needs a GPU but no macOS permission. Close other apps first. It prints this run and the recorded baseline below each other, in the same form.

It ends with `PASS` only if

- all 1,000 interactions are stored once, in the order in which they were made, each with its own label or window and in its own four seconds; the steps are in the same order; and nothing is marked as missed
- every image file belongs to an interaction close to it in time, and none shows what the windows showed only while idle
- the arrow key reaches every step on the timeline in order, and a click on the track goes to that time.

The times do not decide whether it passes. Any selection that takes more than 200 ms is printed as `ISSUE`, and has to be written down [below](#issues).

`./scripts/check` runs a short version with 40 interactions and the first two of these checks, without measuring.

## Recorded baseline

<!-- baseline -->
| | |
|---|---|
| Date | 2026-12-29 |
| Commit | b7ae258 with changes |
| Build type | release (optimised), rustc 1.101.0 |
| macOS | 26.2 (25C56) |
| Machine | Macmini9,1, Apple M1, 16 GB |
| Storage, all files of the session | 258.3 MB |
| Storage, journal and workflow | 0.96 MB and 0.35 MB |
| Storage, screenshots | 950 files of 1280 by 960 pixels |
| Session load, reading the files, 20 times | 10.4 ms median, 10.7 ms p95, 10.8 ms longest |
| Session load, until the first step is drawn, 5 times | 35.2 ms median, 35.5 ms p95, 35.8 ms longest |
| Timeline selection, arrow keys, Home and End, 1012 times | 18.0 ms median, 24.5 ms p95, 25.5 ms longest |
| Timeline selection, click on the track, 200 times | 24.4 ms median, 24.7 ms p95, 25.7 ms longest |
| Input callback, 31500 events | 0.08 µs median, 0.12 µs p95, 0.12 µs p99, 16.8 µs longest |
<!-- end -->

To record a new one, replace this table with the one the script prints for "This run".

## Issues

None: no selection took more than 200 ms in this run.

## What is measured

**The recording:** ten blocks of 12 minutes. Each has 100 interactions, 4 seconds apart, and then more than 5 minutes in which nothing is done but the windows go on changing. In 20 interactions there are 7 clicks, 1 of them without accessibility data and 1 that changes nothing on screen, 2 double-clicks, 2 right-clicks, 3 scrolls, 2 drags, and 1 each of focus change, text entry, checkpoint and window change. The clock is simulated, so two hours take under a minute; screenshots are taken twice a simulated second, as in a real recording.

| Figure | What it is |
|---|---|
| Storage | The files of the finished session. The windows show made-up lines like text, new in part after nearly every interaction. Real windows compress differently, and Retina ones are larger, so real sessions can be much smaller or larger |
| Session load, reading the files | Opening the session in storage, without a screen. The files are already in the memory of macOS |
| Session load, until the first step is drawn | From opening the recording in the app until its review is drawn, with the images of the first step |
| Timeline selection | From a key press or click until the step and its images are read from disk and drawn by the GPU, in a window of 1280 by 800 points off screen. Includes copying the result back from the GPU, which the app does not do. Does not include waiting for the display |
| Input callback | One call of the function that macOS calls for each mouse event, for 1,000 clicks, right-clicks, drags and scrolls with 120 events a second. The events are made in memory and handed to it directly, never posted to macOS, and are separate from the recording above. How macOS itself behaves with the event tap is not measured |

Nobody has measured any of this in a recording made on a real Mac; see BL-01 and BL-02 in the [checklist](real-mac-checklist.md#long-recordings).
