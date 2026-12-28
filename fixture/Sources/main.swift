import AppKit

final class AppDelegate: NSObject, NSApplicationDelegate {
    private var windows: [NSWindow] = []
    private var unrelated: [NSWindow] = []
    private let appointment = AppointmentFlow()

    func applicationDidFinishLaunching(_ notification: Notification) {
        let controls = makeControlsWindow { [unowned self] in openUnrelated(nil) }
        let canvas = makeCanvasWindow()
        let motion = makeMotionWindow()
        let booking = appointment.open()
        windows = [controls, canvas, motion, booking]

        NSApp.mainMenu = makeMenu()
        arrange([[controls], [canvas, motion], [booking]])
        for window in windows.reversed() { window.makeKeyAndOrderFront(nil) }
        NSApp.activate(ignoringOtherApps: true)
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    /// Lays the windows out in columns from the top left of the main display.
    private func arrange(_ columns: [[NSWindow]]) {
        guard let screen = NSScreen.main?.visibleFrame else { return }
        var x = screen.minX + 12
        for column in columns {
            var y = screen.maxY - 12
            for window in column {
                window.setFrameTopLeftPoint(NSPoint(x: x, y: y))
                y -= window.frame.height + 12
            }
            x += (column.map(\.frame.width).max() ?? 0) + 12
        }
    }

    private func makeMenu() -> NSMenu {
        let app = NSMenu()
        app.addItem(
            withTitle: "Quit Demonstral Fixture", action: #selector(NSApplication.terminate(_:)),
            keyEquivalent: "q")

        let list = NSMenu(title: "Windows")
        for (index, window) in windows.enumerated() {
            let item = list.addItem(
                withTitle: window.title, action: #selector(showWindow(_:)), keyEquivalent: "")
            item.tag = index
        }
        list.addItem(.separator())
        list.addItem(
            withTitle: "Open unrelated window", action: #selector(openUnrelated(_:)), keyEquivalent: "")

        let bar = NSMenu()
        for menu in [app, list] {
            let item = bar.addItem(withTitle: menu.title, action: nil, keyEquivalent: "")
            item.submenu = menu
        }
        return bar
    }

    @objc private func showWindow(_ item: NSMenuItem) { windows[item.tag].makeKeyAndOrderFront(nil) }

    @objc private func openUnrelated(_ sender: Any?) {
        let window = makeUnrelatedWindow(number: unrelated.count + 1)
        unrelated.append(window)
        window.center()
        window.makeKeyAndOrderFront(nil)
    }
}

NSWindow.allowsAutomaticWindowTabbing = false
let app = NSApplication.shared
let delegate = AppDelegate()
app.delegate = delegate
app.setActivationPolicy(.regular)
app.run()
