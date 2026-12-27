# Real-Mac checklist

What a person has tried on a real Mac, using the locally signed app. Automated tests, CI and checks run by a coding agent do not count here.

**Result** is `pass`, `fail` or `not yet verified`. Set it to `pass` or `fail` only after trying the item yourself, and fill in every column:

- **macOS:** `sw_vers -productVersion`
- **Machine:** model and chip, such as "MacBook Air, M2"
- **Build:** the commit (`git rev-parse --short HEAD`) and signing identity, such as "1a2b3c4, ad-hoc"
- **Date:** YYYY-MM-DD

If a later change affects an item, set it back to `not yet verified`. Describe failures under Notes. Each feature adds its own items when it lands.

## App shell

Build with `./scripts/bundle`, then open `target/release/Demonstral.app` from Finder.

| ID | Item | Result | macOS | Machine | Build | Date |
|---|---|---|---|---|---|---|
| SH-01 | The app opens to the library and shows "No demonstrations yet" | not yet verified | | | | |
| SH-02 | Finder and the Dock show the Demonstral icon | not yet verified | | | | |
| SH-03 | The logo is sharp, and headings use Space Grotesk and body text Inter | not yet verified | | | | |
| SH-04 | Switching between light and dark in System Settings while the app is open updates it at once | not yet verified | | | | |
| SH-05 | At the smallest window size, text wraps and the content scrolls | not yet verified | | | | |
| SH-06 | Command-Q quits, and so does closing the window | not yet verified | | | | |
| SH-07 | macOS asks for no permissions when the app is opened and used | not yet verified | | | | |
| SH-08 | VoiceOver reads the logo, headings and text in order | not yet verified | | | | |
| SH-09 | The app opens on macOS 14, the declared minimum | not yet verified | | | | |

## Notes

None yet.
