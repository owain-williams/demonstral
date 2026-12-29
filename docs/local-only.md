# Local only

Demonstral makes no network connections, and writes nothing you captured or wrote into a log. This is how that is checked.

**Status:** the automated checks below pass. The app has not been watched through a whole recording, review and export on a real Mac yet; see LO-01 to LO-05 in the [checklist](real-mac-checklist.md#local-only-and-logs).

## Watch the app for connections

**Any network socket is a failure**, whatever it is for: a connection, a lookup, a socket that only listens, or one that stays on this Mac. There is no list of exceptions.

You need the locally signed app, its three permissions and the fixture. It takes about ten minutes.

1. Quit Demonstral. Run `./scripts/bundle` and `./scripts/fixture`.
2. Run `./scripts/watch-network`. It first opens a test connection of its own and stops if it does not notice it. Then it waits for Demonstral.
3. Open `target/release/Demonstral.app`. Create a demonstration named `mk7 name`, with the goal `mk7 goal`.
4. **Record:** choose Fixture Controls and press Start. Click Approve, click into Note and type `mk7 typed`, pause, resume, add a checkpoint labelled `mk7 checkpoint`, and stop.
5. **Review:** write `![mk7](https://example.com/mk7.png)` as the instruction of a step. Add a text label `mk7 label` to a screenshot, redact an area, play the recording, delete a step and decide the others.
6. **Preview:** open the export screen, confirm, and look at every part of the guide in each format.
7. **Export** as a folder, as a ZIP file and as text-only Markdown, and press "Show in Finder". Export once more to a name that is taken by another file, which fails.
8. Quit Demonstral. The script ends with `PASS` or `FAIL`, how often it looked and for how long.
9. Search what macOS logged for the app. It has to print 0:

   ```sh
   log show --last 30m --info --debug --predicate 'process == "demonstral"' | grep -ciE 'mk7|Fixture Controls|Approve'
   ```

10. Record the results under LO-01 to LO-05 in the checklist.

Keep the destination on a local disk. On a network folder macOS itself connects to the server, which is not part of this check.

**What it cannot see:**

- The script asks macOS for the sockets of the process again and again, many times a second. A socket that is open for less time than that between two looks can be missed. The check of the built app below does not depend on timing.
- What other processes do for Demonstral. The save dialog, Finder, and System Settings after "Open Settings" are parts of macOS.

With administrator access, `sudo tcpdump -i pktap,all -k NP -Q "proc = demonstral or eproc = demonstral"` shows every packet, without gaps. Nobody has tried this command for Demonstral yet. Any packet is a failure.

## What is checked automatically

`./scripts/check` runs all of these, also in CI.

| Check | Fails if | Where |
|---|---|---|
| Source | Demonstral's own code uses networking, starts another program, loads something by URL, gives GPUI an HTTP client, or names telemetry or an updater. The only URLs it may open are those of System Settings | `crates/platform/tests/sources.rs` |
| Dependencies | A package in the app, direct or indirect, mentions networking in its name or source and is not on the reviewed list, or a reviewed one has another version than the one reviewed or a feature on that lets it connect | `crates/boundaries/src/network.rs` |
| Built app | The binary imports a system function that opens or looks up a connection, links a networking framework or a library that is not part of macOS, or names a class that loads URLs. `scripts/bundle` runs this on every build, so an app that fails is not bundled | `scripts/local-only` |
| Journey | In a synthetic recording, review and export, any unique text or position gets into the output of the app or a library, including when saving, deleting, exporting or opening fails and after a panic; or anything paused, suspended, redacted, deleted or excluded gets into a folder, ZIP or text-only export | `crates/app/src/workspace/journey_tests.rs` |
| Preview | Remote images and links in captured or written text are requested or opened | the same file |
| Monitor | `scripts/watch-network` does not notice a connection | `scripts/check` |

The journey and preview tests use a stand-in for macOS. The journey turns on all logging of every library, which is more than the app does: it has no logger, so what libraries log goes nowhere.

### When a dependency is reported

The dependency check names the package, and what it mentions or which version was not reviewed. An upgrade of a reviewed package is reported because its new source may do something else with the network.

1. Read what the package does with the network, and which of its features turn that on.
2. If the app could make a connection with it, do not add it, or turn that feature off.
3. Otherwise add it to `REVIEWED`, or its new version to its entry, with the reason, and with the features that have to stay off. The change is then part of the review of the pull request.

An entry that is no longer needed is reported too.

## Logs

Demonstral keeps no log file. It writes to standard error in three cases: there is no home folder, its window does not open, or it has an internal error. For the last it gives only the place in the source code, because the message of a panic can quote a text.

Error messages on screen can name a step, an input or a file. They are not logged.
