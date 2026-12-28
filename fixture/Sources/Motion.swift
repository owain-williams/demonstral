import AppKit

/// Changes ten times a second for as long as the app runs. The frame number never repeats.
final class RestlessView: NSView {
    private var frameNumber = 0

    override init(frame: NSRect) {
        super.init(frame: frame)
        startTimer(every: 0.1) { [weak self] _ in
            self?.frameNumber += 1
            self?.needsDisplay = true
        }
    }
    required init?(coder: NSCoder) { nil }

    override func draw(_ dirtyRect: NSRect) {
        NSColor.quaternaryLabelColor.setFill()
        bounds.fill()
        NSColor.systemPurple.setFill()
        let travel = bounds.width - 40
        NSRect(x: CGFloat(frameNumber * 7 % Int(travel)), y: 0, width: 40, height: 20).fill()
        NSAttributedString(
            string: "Frame \(frameNumber)", attributes: [.foregroundColor: NSColor.labelColor]
        ).draw(at: NSPoint(x: 8, y: 28))
    }
}

func makeMotionWindow() -> NSWindow {
    let view = RestlessView()
    fix(view, width: 368, height: 50)
    var count = 0
    let status = text("Not clicked")
    let content = column([
        heading("Never settles"),
        view,
        row(
            button("Click while moving") {
                count += 1
                status.stringValue = "Clicked \(count)"
            }, status),
    ])
    return makeWindow("Fixture Motion", size: NSSize(width: 400, height: 145), content: content)
}
