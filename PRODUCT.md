# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Stack

- **App:** native macOS-first desktop app in Rust with GPUI. The `web` value above is the closest one the schema allows (`web`, `ios`, `android`, `adaptive`); it does not mean the app has a browser interface. iOS and Android guidance does not apply.
- **App tokens:** `brand/design/tokens.json`.
- **Web surfaces (marketing site and similar):** `brand/design/tokens.css`. Framework and host are undecided.
- **Status:** the library creates, lists, opens and deletes named drafts, which are stored locally. Opening a draft shows permission status, lets the user choose one or more windows, from one app or several, and manages blocked apps. A recording can be started, paused, resumed and stopped from an always-on-top panel, paused and resumed from any app with Control-Option-Command-P, and its panel reached with Control-Option-Command-R, and it keeps clicks, double-clicks, right-clicks, scrolls and drags, each of which becomes one step with its target, time and screenshots of the window from before and after; a scroll also has its direction and extent, and a drag its path, which the review draws on the screenshot. Where the keyboard focus enters a text field, it adds a text-entry step without what was typed, which the user has to explain or exclude before export; other focus changes become steps too. Moving between chosen windows goes on recording and adds a window-change step, and a new window of a recorded app can be added during a recording with "Add this window", which adds a scope-change step. A checkpoint on the panel marks a moment by hand, with an optional human-authored label and one image of the window in use. Menus, sheets and dialogs that macOS shows to be part of the window are included. It suspends itself when no chosen window is safely in use; this, recording several windows, mouse capture, noticing the focus and choosing the screenshots are tested only with a stand-in for macOS. None of this has been checked by a person on a real Mac. Durable storage and crash recovery are tested with synthetic events only. A finished recording can be reviewed: a timeline shows its steps, checkpoints, idle gaps, pauses, interruptions and incomplete evidence at their recorded times, and can be scrubbed and played back at four speeds for review, which does nothing in other apps; each step shows its images with the target outlined, its text and the goal can be edited, an approval gate and branch notes for unobserved alternatives can be added, the workflow's context, limits and unresolved questions can be written down, values that change each time can be described as named inputs of six types, which steps refer to as `{{name}}` and text entries can be linked to, each step is marked reviewed or excluded, and a step can be permanently deleted with its recorded events and the images no other step uses. Steps can be combined, split, moved and added by hand, and changes other than deletions and redactions can be undone and redone until the demonstration is closed. Highlights, arrows, text labels and a crop can be added to a screenshot and changed later without altering the captured image; they are drawn into the exported image, what is outside a crop is left out of it, and the guide describes them as human-authored. Areas of a screenshot can be permanently covered in solid black, and captured app names, window titles and labels removed or replaced, which deletes the originals from Demonstral's storage. Once every step is decided, a goal is written and a final privacy check is confirmed, the recording can be exported to a folder with Markdown, JSON and screenshots, to a ZIP file with the same content, or to one Markdown file that names the screenshots it leaves out. The export screen first shows the generated guide with its final images, counts what the bundle holds, and names whatever makes it invalid; before the review is complete, a draft of the guide can be shown. An earlier export of the same demonstration can be replaced after confirming; nothing else at the destination is ever overwritten. So the flow from click to export exists in full, but it is tested with synthetic recordings only, and no recording of a real app has been taken through it by a person. Everything can be done with the keyboard, reduced motion is followed, and controls have VoiceOver labels; `docs/accessibility.md` records the contrast of every colour pair and the known VoiceOver gaps, and none of it has been checked by a person on a real Mac. A developer probe has tried part of the macOS capture approach; `docs/capture-trial.md` lists what is still unverified. `scripts/baseline` takes 1,000 synthetic interactions over a simulated two hours through recording and review; `docs/baseline.md` records the figures for comparison between versions, not as performance claims. `docs/pilots` has the instructions, prompts and scoring sheet for three pilots with an AI agent, and a sample bundle made from synthetic data; no pilot has been run yet. **The MVP is not complete:** no person has started the run through `docs/real-mac-checklist.md`, which also lists the untested macOS versions and hardware, and the pilots are outstanding. See `README.md`.

## Users

**Primary: automation builders.** Consultants or internal teams who capture other people's processes and turn them into agent workflows. The person who knows the process and the person building the workflow may therefore be different people.

No secondary audience is confirmed. The brand book's website mockup has a "For developers" navigation item, but that is concept material.

## Product Purpose

Demonstral captures a deliberately started, scoped computer demonstration, turns its actions and evidence into reviewable steps, and exports a portable, agent-ready workflow bundle.

It exists because the way people work is hard to put into words. Its promise is to make an experienced user's tacit knowledge visible and transferable.

Success metrics are undecided.

## Positioning

- **Category:** agent demonstration workspace.
- **One-liner:** Show an AI agent how you do a task, one meaningful interaction at a time.
- **Mechanism:** it captures meaningful actions with contextual evidence rather than hours of idle video. Each step gets intent, an expected outcome, and privacy or approval boundaries before anything is exported.
- **Local-first** is the stated design intent. Automated checks show that the app has no code, dependency or system import that opens a connection, and that nothing captured or written gets into its logs. It has not been verified by watching the app during a whole recording and export on a real Mac; `docs/local-only.md` has the procedure.

## Operating Context

The intended workflow is **Capture, Review, Hand off**:

1. **Capture:** the user deliberately starts a recording with a defined source scope. Actions, context and screenshots are collected.
2. **Review:** the user checks before/after evidence for each step, edits its intent and expected outcome, and removes sensitive information.
3. **Hand off:** the user exports a bundle containing a human-readable guide, structured events and reviewed evidence.

Which agents or tools consume the bundle is undecided.

## Capabilities and Constraints

Of the behaviour below, only visible recording state, immediate pause and stop, and automatic suspension exist, for recordings of clicks, scrolls, drags, focus changes and text entries, a review decision for each step, a timeline with idle gaps and review-only playback, annotations of screenshots, permanent redaction, and an export with a preview that stays unavailable until the review is complete and the bundle is valid. These are the product rules future work must preserve:

- Recording is never invisible. Capture state, source scope, elapsed time, and pause and stop controls are always clear.
- Stop and pause respond immediately.
- Review playback is separate from automation. Playback is not replay.
- Redaction is a deliberate review state, never represented by an ambiguous blur alone.
- Export stays unavailable until required privacy checks are complete, and the interface shows what remains.
- Idle gaps remain visible in the timeline against real elapsed time.

**Terminology:** demonstration, step, evidence, intent, expected outcome, checkpoint, source scope, handoff. Outputs are "structured demonstration guides" or "agent-ready workflow bundles".

**Capture method:** chosen provisionally in `docs/capture-trial.md`, pending the real-Mac checks listed there.

**Bundle format:** a folder, or a ZIP file that expands to the same, with `manifest.json`, `workflow.json`, `workflow.md`, `events.jsonl` and `screenshots/`, described by the versioned schemas in `schemas/bundle`. Every bundle is checked against them, and for IDs, references, paths and hashes, before it is put in place. Exporting the same revision again with the same version of Demonstral differs only in the export time in the manifest. A text-only export is one Markdown file made from the same reviewed content after the same checks.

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
