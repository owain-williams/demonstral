# Demonstral — design system v1.0

**Purpose:** Teach agents by doing. Demonstral captures a deliberately started, scoped computer demonstration, turns actions and evidence into reviewable steps, and exports a portable agent-ready workflow. This is a brand concept and design handoff, not proof that the app is shipped or that agents will execute a workflow successfully.

## Brand personality
- Human expertise, machine-readable precision. Calm, assured, practical and a little rebellious.
- The category: **agent demonstration workspace**. Describe the outputs as structured demonstration guides or agent-ready workflow bundles.
- Primary tagline: **Teach agents by doing.**
- Campaign: **Stop explaining. Start showing.**
- Supporting language: Capture. Review. Hand off.
- Promise: make an experienced user's tacit knowledge visible and transferable. Do not claim model-weight training, autonomous replay, guaranteed execution, zero risk, universal app compatibility, or that a human approval is unnecessary.

## The route
The symbol is an open capital D drawn as a single route from the origin node to the orange destination node. Use the furnished SVG masters, not retyped or approximated logos. One continuous stroke communicates a sequence, and the final node is the handoff. In monochrome use the supplied one-colour versions. Keep at least one node diameter of clear space on each side; on the standalone icon use the supplied padded artboard. Minimum lockup width 140 px; below that use the standalone mark. At very small sizes use favicon-16/32. Do not stretch, recolour, rotate, fill the gap or put the mark on a busy image. The wordmark is drawn as paths from Space Grotesk Bold, so it does not need installed fonts.

## Colours
- Ink #161716 — primary dark canvas and text, authority.
- Paper #F5F1E8 — warm light surface / dark-mode text, a human editorial feel.
- Signal #FF5B35 — action, record, handoff, focus; use sparingly. Use Ink text on Signal. Never white text on Signal or Signal body text on Paper.
- Evidence #3459F5 — links, selection, trace references (light mode only); dark mode uses #A8B7FF for text.
- Stone #C6C2B6 — panel boundaries and secondary surfaces, never body copy.
- Semantic states differ from the brand: green reviewed, amber warning, red blocked/error, neutral draft; always label with text/icon, not colour alone.
- Use design/tokens.json for native application integration and design/tokens.css for web. Ink/Paper and Ink/Signal are strong foreground/background pairings. Verify contrast for derived states and real text sizes; decorative lines are not input boundaries.

## Typography
Space Grotesk Bold headings and brand; Inter for reading and interface text; DM Mono for timestamps, filenames and trace data. Avoid using mono for long prose. Use system fallback until fonts load. Font binaries and their SIL OFL notices are included under typography/. Hierarchy: 56–92 marketing display, 28–36 section title, 20 subheading, 14–16 body, 12 minimum metadata. Do not use all-caps paragraph text. Marketing display tight tracking (-0.055em); UI normal tracking. Prefer sentence case.

## Layout & product
Use 4 px baseline: 4,8,12,16,24,32,48,64,96. Thin solid borders, 6 px control corners, 12 px panels, generous whitespace around reading. Avoid excessive nested cards, neon, gradients, glassmorphic effects and robot imagery. The trace line, numbered evidence frames, fine technical grid and orange endpoint are a graphic system; use them for real sequence or editorial artwork, not fake data.

Main recording workspace: persistent clear capture state, source scope, elapsed time and obvious pause/stop controls; no invisible recording. Left: workflow and event/step navigation. Center: before/after evidence and target annotation. Right: editable intent/outcome, redaction state and approval gates. Bottom: scrub-able timeline with real elapsed time, event checkpoints and visible idle gaps rather than constant video frames. Keep playback separate from automation (review playback is not replay). Make sensitive evidence review conspicuous. All screens are concept mockups, not implemented features.
- Primary button: Signal background, Ink text, 6 px radius, 14 px Inter Bold.
- Secondary button: outlined, accessible text, no decorative shadow.
- Selected frame: Evidence border/chip with visible selection label.
- Redaction is a deliberate review state, never represented by an ambiguous blur alone.
- Export remains unavailable until required privacy checks complete; show what remains.

## Motion
Use the trace from origin to destination (900 ms once), fast state changes 120 ms, panel transitions 200 ms, no continuous decorative movement. Stop/pause controls should respond immediately. Respect system reduce-motion preferences. Do not imply background capture with a decorative pulsing dot; recording state must be explicit.

## Launch language
Hero: Stop explaining. Start showing.
Subhead: Demonstral captures the meaningful actions in a computer workflow, lets you review the evidence, and packages the result for an AI agent.
Three verbs: Capture the work. Review the evidence. Hand off the guide.
CTA before release: Join the early access list / Explore the concept (only if the actual flow exists); after release use Download for macOS only when a compatible build exists. Never add fake customer logos, ratings, signups, testimonials or performance numbers.

GitHub description: A local-first desktop workspace for turning human computer demonstrations into structured, reviewable agent-ready guides.
Product one-liner: Show an AI agent how you do a task, one meaningful interaction at a time.
Privacy copy: You choose what to record and what to include in the reviewed export. Sensitive information belongs outside the recording or must be removed before sharing.
