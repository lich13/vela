import AppKit

// The rows of the tray menu's quota, drawn. `tray_quota.rs` says what each
// row is. A title and a row of periods get an attributed title made of that
// here; whatever else a row says is left as its text. The text Rust gave an
// item stays its title, which is what is read out and searched.

/// A row as Rust tells it.
private struct TrayRow: Decodable {
    /// `title`, `detail` or `plain`.
    let kind: String
    let client: String?
    /// Whose account a title is of, or what the periods of a detail are of.
    let name: String?
    let plan: String?
    let current: Bool?
    let refreshedAt: String?
    let periods: [TrayPeriod]?
}

private struct TrayPeriod: Decodable {
    let label: String
    let period: String?
    /// What is left of it, where the service said.
    let left: TrayLeft?
}

private struct TrayLeft: Decodable {
    let percent: String
    /// How many cells of the bar are filled.
    let filled: Int
    /// `normal`, `orange` or `red`.
    let tone: String
}

/// How many cells a bar has. Every cell is the same character, so that all
/// are as wide: a filled one and an empty one differ in colour alone.
private let trayCells = 12
private let trayCell = "▰"
/// What every row under a title starts with.
private let trayIndent = "    "

private func trayWidth(_ text: String, _ font: NSFont) -> CGFloat {
    NSAttributedString(string: text, attributes: [.font: font]).size().width
}

private struct TrayLayout {
    /// The menu's own font, in its own size.
    let font: NSFont
    let bold: NSFont
    /// Digits that are all as wide, for the numbers.
    let digits: NSFont
    /// Smaller monospaced-digit font for period windows and refresh stamps.
    let smallDigits: NSFont
    let columns: NSParagraphStyle
    let titleStyle: NSParagraphStyle
    let slotHasPeriod: [Bool]
    /// How many periods a row that says what they are of has at most. What
    /// they are of is said after as many, in every such row.
    let named: Int

    init(_ rows: [TrayRow]) {
        let font = NSFont.menuFont(ofSize: 0)
        let bold = NSFont.boldSystemFont(ofSize: font.pointSize)
        let digits = NSFont.monospacedDigitSystemFont(ofSize: font.pointSize, weight: .regular)
        let smallSize = max(11, font.pointSize - 2)
        let smallDigits = NSFont.monospacedDigitSystemFont(ofSize: smallSize, weight: .regular)
        let details = rows.filter { $0.kind == "detail" }
        let titles = rows.filter { $0.kind == "title" }
        let space = trayWidth(" ", font)
        let bar = trayWidth(String(repeating: trayCell, count: trayCells), font)
        let maxSlots = details.map { $0.periods?.count ?? 0 }.max() ?? 0

        var hasPeriod: [Bool] = []
        var stops: [NSTextTab] = []
        var start = trayWidth(trayIndent, font)
        var detailRightEdge = start
        for slot in 0..<maxSlots {
            let slotItems: [TrayPeriod] = details.compactMap { row in
                guard let periods = row.periods, slot < periods.count else { return nil }
                return periods[slot]
            }
            let labelW = slotItems.map { trayWidth($0.label, font) }.max() ?? 0
            let periodW = slotItems.compactMap { $0.period }.map { trayWidth($0, smallDigits) }.max() ?? 0
            let hasRange = periodW > 0
            hasPeriod.append(hasRange)
            let numberW = max(
                trayWidth("100%", digits),
                slotItems.map { trayWidth($0.left?.percent ?? "—", digits) }.max() ?? 0
            )
            let periodStarts = ceil(start + labelW)
            let afterPeriod = hasRange ? ceil(periodStarts + space + periodW) : periodStarts
            let numberEnds = ceil(afterPeriod + space + numberW) + 1
            let barStarts = ceil(numberEnds + space)
            let nextStarts = ceil(barStarts + space + bar + space)
            stops.append(NSTextTab(textAlignment: .left, location: periodStarts))
            stops.append(NSTextTab(textAlignment: .right, location: numberEnds))
            stops.append(NSTextTab(textAlignment: .left, location: barStarts))
            stops.append(NSTextTab(textAlignment: .left, location: nextStarts))
            detailRightEdge = max(detailRightEdge, barStarts + space + bar)
            start = nextStarts + 3 * space
        }
        let named = details.filter { $0.name != nil }.map { $0.periods?.count ?? 0 }.max() ?? 0
        if named > 0 {
            let trackMaxW = details.compactMap { $0.name }.map { trayWidth($0, font) }.max() ?? 0
            if named <= maxSlots {
                let trackStart = stops[4 * named - 1].location + 3 * space
                detailRightEdge = max(detailRightEdge, trackStart + trackMaxW)
            }
        }
        var titleMaxRight = detailRightEdge
        for t in titles {
            var leftW = trayWidth(t.client ?? "", bold)
            if let name = t.name { leftW += trayWidth(" · " + name, font) }
            if let plan = t.plan { leftW += trayWidth("（" + plan + "）", font) }
            if t.current == true { leftW += trayWidth(" ✓", font) }
            if let refreshed = t.refreshedAt {
                let refW = trayWidth(refreshed, smallDigits)
                titleMaxRight = max(titleMaxRight, leftW + 3 * space + refW)
            } else {
                titleMaxRight = max(titleMaxRight, leftW)
            }
        }

        let style = NSMutableParagraphStyle()
        style.tabStops = stops
        style.lineBreakMode = .byClipping

        let tStyle = NSMutableParagraphStyle()
        tStyle.tabStops = [NSTextTab(textAlignment: .right, location: titleMaxRight)]
        tStyle.lineBreakMode = .byClipping

        self.font = font
        self.bold = bold
        self.digits = digits
        self.smallDigits = smallDigits
        self.columns = style
        self.titleStyle = tStyle
        self.slotHasPeriod = hasPeriod
        self.named = named
    }

    /// What `row` is drawn as, nothing where it is drawn as its text.
    func drawn(_ row: TrayRow) -> NSAttributedString? {
        switch row.kind {
        case "title": return title(row)
        case "detail": return detail(row)
        default: return nil
        }
    }

    private func title(_ row: TrayRow) -> NSAttributedString {
        let text = NSMutableAttributedString()
        func add(_ string: String, _ font: NSFont, _ color: NSColor) {
            text.append(
                NSAttributedString(string: string, attributes: [.font: font, .foregroundColor: color]))
        }
        add(row.client ?? "", bold, .labelColor)
        if let name = row.name {
            add(" · " + name, font, .labelColor)
        }
        if let plan = row.plan {
            add("（" + plan + "）", font, .secondaryLabelColor)
        }
        if row.current == true {
            add(" ✓", font, .labelColor)
        }
        if let refreshed = row.refreshedAt {
            add("\t", font, .secondaryLabelColor)
            add(refreshed, smallDigits, .secondaryLabelColor)
            text.addAttribute(
                .paragraphStyle, value: titleStyle, range: NSRange(location: 0, length: text.length))
        }
        return text
    }

    private func detail(_ row: TrayRow) -> NSAttributedString {
        let text = NSMutableAttributedString()
        func add(_ string: String, _ font: NSFont, _ color: NSColor? = nil) {
            var attributes: [NSAttributedString.Key: Any] = [.font: font]
            attributes[.foregroundColor] = color
            text.append(NSAttributedString(string: string, attributes: attributes))
        }
        var next = 0
        func tab(to stop: Int, _ spaces: String = "") {
            add(String(repeating: "\t", count: max(0, stop - next + 1)) + spaces, font)
            next = max(next, stop + 1)
        }
        add(trayIndent, font)
        for (slot, period) in (row.periods ?? []).enumerated() {
            if slot > 0 {
                tab(to: 4 * slot - 1, "   ")
            }
            add(period.label, font, .secondaryLabelColor)
            if slot < slotHasPeriod.count && slotHasPeriod[slot] {
                tab(to: 4 * slot, " ")
                if let range = period.period {
                    add(range, smallDigits, .secondaryLabelColor)
                }
            }
            tab(to: 4 * slot + 1, " ")
            guard let left = period.left else {
                add("—", digits, .secondaryLabelColor)
                continue
            }
            add(left.percent, digits)
            tab(to: 4 * slot + 2, " ")
            let filled = min(max(left.filled, 0), trayCells)
            let tone: NSColor? =
                left.tone == "red" ? .systemRed : left.tone == "orange" ? .systemOrange : nil
            add(String(repeating: trayCell, count: filled), font, tone)
            add(String(repeating: trayCell, count: trayCells - filled), font, .tertiaryLabelColor)
        }
        if let name = row.name, named > 0 {
            tab(to: 4 * named - 1, "   ")
            add(name, font, .secondaryLabelColor)
        }
        text.addAttribute(
            .paragraphStyle, value: columns, range: NSRange(location: 0, length: text.length))
        return text
    }
}

/// Draws the items of `menu` from `first` on the way `json` says, a JSON array
/// with one element for each of them in their order. The items after these
/// are not touched. Called on the main thread.
@_cdecl("vela_tray_menu_style")
public func vela_tray_menu_style(
    _ menu: UnsafeRawPointer?, _ first: Int, _ json: UnsafePointer<CChar>?
) {
    guard let menu = menu, let json = json, first >= 0,
        let rows = try? JSONDecoder().decode(
            [TrayRow].self, from: Data(bytes: json, count: strlen(json)))
    else { return }
    let items = Unmanaged<NSMenu>.fromOpaque(menu).takeUnretainedValue()
    let layout = TrayLayout(rows)
    for (offset, row) in rows.enumerated() {
        guard first + offset < items.numberOfItems, let item = items.item(at: first + offset)
        else { return }
        let drawn = layout.drawn(row)
        // An item that is drawn as it is to be is left alone, so that a menu
        // that is open draws only what changed.
        if let drawn = drawn {
            if item.attributedTitle?.isEqual(to: drawn) == true { continue }
        } else if item.attributedTitle == nil {
            continue
        }
        // Giving an item an attributed title makes its characters the title
        // as well, and taking it away leaves them there.
        let title = item.title
        item.attributedTitle = drawn
        if item.title != title {
            item.title = title
        }
    }
}
