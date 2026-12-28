import AppKit

/// Window background. It takes focus when a window opens and when it is clicked,
/// so no text field is focused until the tester chooses one.
final class Background: NSView {
    override var acceptsFirstResponder: Bool { true }
    override func mouseDown(with event: NSEvent) { window?.makeFirstResponder(self) }
}

/// Runs a closure as a control's action.
final class Handler: NSObject {
    private let run: () -> Void
    init(_ run: @escaping () -> Void) { self.run = run }
    @objc func fire(_ sender: Any?) { run() }
}

private var handlerKey: UInt8 = 0

extension NSControl {
    func onAction(_ run: @escaping () -> Void) {
        let handler = Handler(run)
        // Controls hold their target weakly, so tie the handler's lifetime to the control.
        objc_setAssociatedObject(self, &handlerKey, handler, .OBJC_ASSOCIATION_RETAIN)
        target = handler
        action = #selector(Handler.fire(_:))
    }

    /// Accessibility hit-testing returns a control's cell, so the label has to be on the cell.
    func label(_ text: String) { cell?.setAccessibilityLabel(text) }
}

func button(_ title: String, _ run: @escaping () -> Void) -> NSButton {
    let button = NSButton(title: title, target: nil, action: nil)
    button.onAction(run)
    return button
}

func popUp(_ label: String, _ items: [String], _ run: @escaping () -> Void) -> NSPopUpButton {
    let popUp = NSPopUpButton()
    popUp.addItems(withTitles: items)
    popUp.label(label)
    popUp.onAction(run)
    return popUp
}

func heading(_ text: String) -> NSTextField {
    let label = NSTextField(labelWithString: text)
    label.font = .boldSystemFont(ofSize: NSFont.systemFontSize)
    return label
}

func text(_ text: String) -> NSTextField {
    let label = NSTextField(wrappingLabelWithString: text)
    label.isSelectable = false
    return label
}

func row(_ views: NSView...) -> NSStackView {
    let stack = NSStackView(views: views)
    stack.spacing = 8
    return stack
}

func column(_ views: [NSView]) -> NSStackView {
    let stack = NSStackView(views: views)
    stack.orientation = .vertical
    stack.alignment = .leading
    stack.spacing = 8
    return stack
}

func fix(_ view: NSView, width: CGFloat, height: CGFloat) {
    view.translatesAutoresizingMaskIntoConstraints = false
    NSLayoutConstraint.activate([
        view.widthAnchor.constraint(equalToConstant: width),
        view.heightAnchor.constraint(equalToConstant: height),
    ])
}

func makeWindow(_ title: String, size: NSSize, content: NSView) -> NSWindow {
    let window = NSWindow(
        contentRect: NSRect(origin: .zero, size: size),
        styleMask: [.titled, .closable, .miniaturizable], backing: .buffered, defer: false)
    window.title = title
    window.isReleasedWhenClosed = false
    window.isRestorable = false
    window.tabbingMode = .disallowed

    let background = Background()
    content.translatesAutoresizingMaskIntoConstraints = false
    background.addSubview(content)
    NSLayoutConstraint.activate([
        content.topAnchor.constraint(equalTo: background.topAnchor, constant: 16),
        content.leadingAnchor.constraint(equalTo: background.leadingAnchor, constant: 16),
        content.trailingAnchor.constraint(equalTo: background.trailingAnchor, constant: -16),
        content.bottomAnchor.constraint(lessThanOrEqualTo: background.bottomAnchor, constant: -16),
    ])
    window.contentView = background
    window.setContentSize(size)
    window.initialFirstResponder = background
    window.autorecalculatesKeyViewLoop = true
    window.recalculateKeyViewLoop()
    return window
}

/// A timer that keeps running while a menu is open or the mouse is held down.
func startTimer(every interval: TimeInterval, _ tick: @escaping (Timer) -> Void) {
    RunLoop.main.add(Timer(timeInterval: interval, repeats: true, block: tick), forMode: .common)
}
