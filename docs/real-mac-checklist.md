# Real-Mac checklist

This is the only record of what a person has confirmed on a real Mac. Passing
automated checks does not change a result here.

- **Result** is `pass`, `fail` or `not yet verified`. An item nobody has run is `not yet verified`.
- Use the signed app from `./scripts/bundle`, not `cargo run`.
- Fill in every field when you record a result. **Build** is the output of
  `git rev-parse --short HEAD`, plus the signing type (`ad-hoc` or `certificate`).
- After a change that affects an item, set it back to `not yet verified`.
- For a failure, add a note below the table saying what happened.

The MVP is not complete while any item is `fail` or `not yet verified`. Each later
ticket adds the items for the behaviour it introduces.

## App shell

| ID | Check | Result | macOS version | Machine | Build | Date |
|---|---|---|---|---|---|---|
| S1 | `Demonstral.app` opens to the library from Finder | not yet verified | | | | |
| S2 | Finder and the Dock show the Demonstral icon | not yet verified | | | | |
| S3 | The library shows the Demonstral logo, "No recordings yet" and the statement that this build cannot record | not yet verified | | | | |
| S4 | Headings use Space Grotesk, body text uses Inter and step numbers use DM Mono, on a Mac without those fonts installed | not yet verified | | | | |
| S5 | With the app open, switching the system between light and dark changes the colours and logo, and all text stays readable | not yet verified | | | | |
| S6 | At the smallest window size, nothing is cut off and the content scrolls if needed | not yet verified | | | | |
| S7 | Command-W closes the window and quits the app; Command-Q quits the app | not yet verified | | | | |
| S8 | VoiceOver reads the logo, heading and text in order | not yet verified | | | | |
| S9 | Opening and using the app causes no macOS permission prompt | not yet verified | | | | |
| S10 | The app opens on macOS 14, the oldest supported version | not yet verified | | | | |

## Failure notes

None.
