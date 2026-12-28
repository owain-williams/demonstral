import AppKit

/// Books a made-up dog park field. All choices are fixed, and nothing leaves the window.
final class AppointmentFlow {
    private static let fields = ["Meadow Field", "Oak Field"]
    private static let durations = ["30 minutes", "60 minutes"]
    private static let dayWithoutSlots = "Tuesday 2 March 2027"
    private static let dates = ["Monday 1 March 2027", dayWithoutSlots, "Wednesday 3 March 2027"]
    private static let times = ["09:00", "11:30", "15:00"]

    private var field: String?
    private var duration: String?
    private var date: String?
    private var time: String?
    private let page = NSStackView()

    func open() -> NSWindow {
        page.alignment = .top
        showChoices()
        return makeWindow(
            "Fixture Appointment", size: NSSize(width: 400, height: 420), content: page)
    }

    private func show(_ views: [NSView]) {
        page.arrangedSubviews.forEach { $0.removeFromSuperview() }
        page.addArrangedSubview(column(views))
    }

    private func menu(
        _ label: String, _ options: [String], selected: String?, _ choose: @escaping (String?) -> Void
    ) -> NSView {
        let prompt = "Choose a \(label.lowercased())"
        let menu = popUp(label, [prompt] + options) {}
        menu.selectItem(withTitle: selected ?? prompt)
        menu.onAction { [unowned menu] in
            choose(menu.indexOfSelectedItem == 0 ? nil : menu.titleOfSelectedItem)
        }
        return menu
    }

    private func radios(
        _ options: [String], selected: String?, _ choose: @escaping (String) -> Void
    ) -> NSView {
        let group = NSStackView()
        for option in options {
            let radio = NSButton(radioButtonWithTitle: option, target: nil, action: nil)
            radio.state = option == selected ? .on : .off
            radio.onAction { choose(option) }
            group.addArrangedSubview(radio)
        }
        return group
    }

    private func showChoices() {
        // A slot belongs to one field, duration and date, so changing any of them clears it.
        func update(_ change: () -> Void) {
            change()
            time = nil
            showChoices()
        }
        var views: [NSView] = [
            heading("Book a dog park session (demo)"),
            text("Field"),
            menu("Field", Self.fields, selected: field) { value in update { self.field = value } },
            text("Duration"),
            radios(Self.durations, selected: duration) { value in update { self.duration = value } },
            text("Date"),
            menu("Date", Self.dates, selected: date) { value in update { self.date = value } },
            text("Time"),
        ]
        if field == nil || duration == nil || date == nil {
            views.append(text("Choose a field, duration and date to see times."))
        } else if date == Self.dayWithoutSlots {
            views.append(text("No times available. Choose another date."))
        } else {
            views.append(
                radios(Self.times, selected: time) { value in
                    self.time = value
                    self.showChoices()
                })
        }
        let review = button("Review booking") { self.showReview() }
        review.isEnabled = time != nil
        views.append(review)
        show(views)
    }

    private func showReview() {
        guard let field, let duration, let date, let time else { return }
        show([
            heading("Review booking (demo)"),
            text("Field: \(field)"),
            text("Duration: \(duration)"),
            text("Date: \(date)"),
            text("Time: \(time)"),
            text("Price: 10 demo credits"),
            text("Stop here for approval. The next page stands in for payment details."),
            row(
                button("Back") { self.showChoices() },
                button("Continue to sensitive page") { self.showSensitive() }),
        ])
    }

    private func showSensitive() {
        let code = NSSecureTextField()
        code.label("Demo security code")
        fix(code, width: 160, height: 22)
        show([
            heading("Sensitive placeholder (demo)"),
            text("Pause recording before opening this page. Do not enter real details."),
            text("Synthetic secret: FIXTURE-SECRET-7421"),
            row(text("Demo security code"), code),
            row(
                button("Back") { self.showReview() },
                button("Finish demo") { self.showFinished() }),
        ])
    }

    private func showFinished() {
        show([
            heading("Demo finished"),
            text("Nothing was booked, paid or sent."),
            button("Start again") {
                (self.field, self.duration, self.date, self.time) = (nil, nil, nil, nil)
                self.showChoices()
            },
        ])
    }
}
