import AppKit

final class DraggableCard: NSView {
    private var grab = NSPoint.zero

    override init(frame: NSRect) {
        super.init(frame: frame)
        setAccessibilityElement(true)
        setAccessibilityRole(.image)
        setAccessibilityLabel("Draggable card")
    }
    required init?(coder: NSCoder) { nil }

    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    override func mouseDown(with event: NSEvent) { grab = convert(event.locationInWindow, from: nil) }
    override func mouseDragged(with event: NSEvent) {
        guard let area = superview else { return }
        let point = area.convert(event.locationInWindow, from: nil)
        frame.origin = NSPoint(
            x: min(max(point.x - grab.x, 0), area.bounds.width - frame.width),
            y: min(max(point.y - grab.y, 0), area.bounds.height - frame.height))
    }
    override func draw(_ dirtyRect: NSRect) {
        NSColor.systemBlue.setFill()
        NSBezierPath(roundedRect: bounds, xRadius: 6, yRadius: 6).fill()
        NSAttributedString(string: "Drag me", attributes: [.foregroundColor: NSColor.white])
            .draw(at: NSPoint(x: 14, y: 12))
    }
}

final class DropArea: NSView {
    override func draw(_ dirtyRect: NSRect) {
        NSColor.quaternaryLabelColor.setFill()
        bounds.fill()
    }
}

final class TopDownColumn: NSStackView {
    override var isFlipped: Bool { true }
}

func makeCanvasWindow() -> NSWindow {
    let list = TopDownColumn()
    list.orientation = .vertical
    list.alignment = .leading
    list.edgeInsets = NSEdgeInsets(top: 8, left: 8, bottom: 8, right: 8)
    for number in 1...40 {
        let padding = String(repeating: "synthetic text ", count: 6)
        list.addArrangedSubview(NSTextField(labelWithString: "Row \(number): \(padding)end"))
    }
    list.frame.size = list.fittingSize

    let scroll = NSScrollView()
    scroll.hasVerticalScroller = true
    scroll.hasHorizontalScroller = true
    // Overlay scrollers fade out after a scroll, which would delay settling.
    scroll.scrollerStyle = .legacy
    scroll.documentView = list
    scroll.setAccessibilityLabel("Scrolling list")
    fix(scroll, width: 368, height: 200)

    let area = DropArea()
    fix(area, width: 368, height: 130)
    area.addSubview(DraggableCard(frame: NSRect(x: 10, y: 45, width: 80, height: 40)))

    let content = column([heading("Scroll area"), scroll, heading("Drag area"), area])
    return makeWindow("Fixture Canvas", size: NSSize(width: 400, height: 420), content: content)
}
