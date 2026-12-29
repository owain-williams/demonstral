# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Stack

- **App:** native macOS-first desktop app in Rust with GPUI. The `web` value above is the closest one the schema allows (`web`, `ios`, `android`, `adaptive`); it does not mean the app has a browser interface. iOS and Android guidance does not apply.
- **App tokens:** `brand/design/tokens.json`.
- **Web surfaces (marketing site and similar):** `brand/design/tokens.css`. Framework and host are undecided.
- **Status:** the MVP is not complete. See [Status](#status).

## Status

**The MVP is not complete.** No person has started the run through `docs/real-mac-checklist.md`, which also lists the untested macOS versions and hardware, and no pilot with an AI agent has been run.

### Verified by a person on a real Mac

**Nothing yet.** Move a capability here from the list below only when all of its checklist items are `pass`. Until then, do not describe it anywhere as working.

### Implemented, not yet verified

The code for these exists and has automated tests. Those tests use synthetic recordings, and a stand-in for macOS wherever capture is involved, so **they do not show that it works on a real Mac**. The letters are the checklist sections that would verify each one.

| Capability | What the code is meant to do | Checklist |
|---|---|---|
| App and library | Open to a library that creates, lists, opens and deletes demonstrations, stored locally, and recovers them after a crash | SH, LB, RP |
| Setup | Show permission status, let the user choose windows from one app or several, and manage blocked apps | RS |
| Recorder | Start, pause, resume and stop from an always-on-top panel; pause with Control-Option-Command-P and reach the panel with Control-Option-Command-R | RP, CK, KV |
| Suspension | Suspend when no chosen window is safely in use, a permission is lost or a secure field has the focus | AS |
| Interactions | Keep clicks, double-clicks, right-clicks, scrolls and drags as steps with target and time | CL, GS |
| Text entry and focus | Mark where the focus enters a text field, without what was typed, and other focus changes | TE |
| Several windows | Go on recording between chosen windows, and add one with "Add this window" | MW |
| Checkpoints | Mark a moment by hand, with an optional label and one image | CK |
| Screenshots | Keep images of the window from before and after, or say why there is none | SS |
| Menus, sheets and dialogs | Include those that macOS shows to be part of a chosen window | MS |
| Review | Show steps, evidence, a timeline and review-only playback; edit, combine, split, move, add, exclude and delete steps, with undo except for deletions and redactions | RV |
| Workflow document | Describe the goal, context, limits, named inputs, branch notes and approval gates | RV, EX |
| Annotations and redaction | Add highlights, arrows, labels and crops; permanently cover areas and remove captured text | RV |
| Export | Preview, validate and export a folder, a ZIP file or one text-only Markdown file once the review is complete | EX |
| Accessibility | Work with the keyboard only, follow reduced motion and give controls VoiceOver labels; `docs/accessibility.md` has the known gaps | KV |
| Local only | Make no network connections and log nothing captured or written; `docs/local-only.md` has the procedure | LO |
| Long recordings | Stay responsive; `docs/baseline.md` has synthetic figures, which are not performance claims | BL |

A developer probe has tried part of the macOS capture approach; `docs/capture-trial.md` lists what is still unverified. `docs/pilots` has the pilot instructions, the results in `docs/pilots/results` (none yet), and a sample bundle made from synthetic data. `README.md` describes each feature in detail.

## Users

**Primary: automation builders.** Consultants or internal teams who capture other people's processes and turn them into agent workflows. The person who knows the process and the person building the workflow may therefore be different people.

No secondary audience is confirmed. The brand book's website mockup has a "For developers" navigation item, but that is concept material.

## Product Purpose

Demonstral is meant to capture a deliberately started, scoped computer demonstration, turn its actions and evidence into reviewable steps, and export a portable, agent-ready workflow bundle.

It exists because the way people work is hard to put into words. Its promise is to make an experienced user's tacit knowledge visible and transferable.

Success metrics are undecided.

## Positioning

- **Category:** agent demonstration workspace.
- **One-liner:** Show an AI agent how you do a task, one meaningful interaction at a time.
- **Intended mechanism:** it captures meaningful actions with contextual evidence rather than hours of idle video. Each step gets intent, an expected outcome, and privacy or approval boundaries before anything is exported.
- **Local-first** is the stated design intent. Automated checks show that the app has no code, dependency or system import that opens a connection, and that nothing captured or written gets into its logs. It has not been verified by watching the app during a whole recording and export on a real Mac; `docs/local-only.md` has the procedure.

## Operating Context

The intended workflow is **Capture, Review, Hand off**:

1. **Capture:** the user deliberately starts a recording with a defined source scope. Actions, context and screenshots are collected.
2. **Review:** the user checks before/after evidence for each step, edits its intent and expected outcome, and removes sensitive information.
3. **Hand off:** the user exports a bundle containing a human-readable guide, structured events and reviewed evidence.

Which agents or tools consume the bundle is undecided.

## Capabilities and Constraints

These are the product rules that all work must preserve. They are requirements, not verified behaviour; [Status](#status) says what is implemented and what has been verified:

- Recording is never invisible. Capture state, source scope, elapsed time, and pause and stop controls are always clear.
- Stop and pause respond immediately.
- Review playback is separate from automation. Playback is not replay.
- Redaction is a deliberate review state, never represented by an ambiguous blur alone.
- Export stays unavailable until required privacy checks are complete, and the interface shows what remains.
- Idle gaps remain visible in the timeline against real elapsed time.

**Terminology:** demonstration, step, evidence, intent, expected outcome, checkpoint, source scope, handoff. Outputs are "structured demonstration guides" or "agent-ready workflow bundles".

**Capture method:** chosen provisionally in `docs/capture-trial.md`, pending the real-Mac checks listed there.

**Bundle format** (implemented, not yet verified by a person)**:** a folder, or a ZIP file that expands to the same, with `manifest.json`, `workflow.json`, `workflow.md`, `events.jsonl` and `screenshots/`, described by the versioned schemas in `schemas/bundle`. Every bundle is checked against them, and for IDs, references, paths and hashes, before it is put in place. Exporting the same revision again with the same version of Demonstral differs only in the export time in the manifest. A text-only export is one Markdown file made from the same reviewed content after the same checks.

**Undecided:** supported applications, first-release scope, pricing, licence, release date, and platforms after macOS.

## Brand Commitments

The brand pack in `brand/` (v1.0) is binding. `brand/design/design.md` is the authority for identity, visual rules, motion and launch language; this file does not restate them.

- **Name:** Demonstral. It is proposed, not cleared: domain availability and trademark checks are outstanding before public launch.
- **Tagline:** Teach agents by doing.
- **Campaign line:** Stop explaining. Start showing.
- **Voice:** direct, practical, assured, human; calm and a little rebellious.
- **Logos:** use the supplied SVG masters, never retyped or approximated versions.

**Never claim:** model-weight training, autonomous replay, guaranteed execution or accuracy, zero risk, universal app compatibility, or that human approval is unnecessary.

**Calls to action:** "Join the early access list" or "Explore the concept" only when the real flow exists. "Download for macOS" only when a compatible build exists.

## Evidence on Hand

- Brand book: `brand/brand-book.html`, `brand/Demonstral-Brand-Book.pdf`
- Logos and icons: `brand/logos/`, `brand/icons/`
- Campaign art: `brand/campaign/`. `trace-sculpture.png` is generated artwork, not a product screenshot.
- Fonts with OFL notices: `brand/typography/`. Keep the notices when redistributing the fonts.

The brand book's product screens, sample workflow and website are concept mockups with sample data. Do not present them as working features.

**Absent, do not fabricate:** customers, logos, testimonials, ratings, signups, performance figures, real product screenshots, or a live service.

## Product Principles

1. **Recording is always deliberate and visible.** The user chooses what to record and can always see that it is happening.
2. **Evidence sits beside intent.** Each step shows what happened as well as why.
3. **Nothing leaves without review.** Privacy checks and human approval are explicit gates.
4. **Capture what matters.** Meaningful actions take priority over continuous footage.
5. **Claim only what is real.** Concepts are labelled as concepts, and promises match shipped capability.

## Accessibility & Inclusion

No formal standard has been chosen. The brand pack requires:

- Respect for the system reduced-motion preference.
- States labelled with text or an icon, never by colour alone.
- Contrast verified for derived states and at real text sizes. The calculated ratios are in `docs/accessibility.md`.
