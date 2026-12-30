import AppKit

// The rows of the tray menu's quota, drawn. `tray_quota.rs` says what each
// row is. A title, a track heading, and a single period row get an attributed
// title made of that here; whatever else a row says is left as its text. The
// text Rust gave an item stays its title, which is what is read out and
// searched.

/// A row as Rust tells it.
private struct TrayRow: Decodable {
    /// `separator`, `title`, `track`, `detail` or `plain`.
    let kind: String
    let client: String?
    /// Whose account a title is of, or the track heading when `kind == "track"`.
    let name: String?
    /// With the brackets around it.
    let plan: String?
    let current: Bool?
    let refreshedAt: String?
    /// Present when `kind == "detail"`.
    let label: String?
    let period: String?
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
private let trayTrackIndent: CGFloat = 10
private let trayDetailIndent: CGFloat = 18

private func trayWidth(_ text: String, _ font: NSFont) -> CGFloat {
    NSAttributedString(string: text, attributes: [.font: font]).size().width
}

private struct TrayLayout {
    /// The menu's own font, in its own size.
    let font: NSFont
    let bold: NSFont
    let trackFont: NSFont
    let labelFont: NSFont
    /// Digits that are all as wide, for the numbers.
    let digits: NSFont
    let barFont: NSFont
    /// Smaller monospaced-digit font for period windows and refresh stamps.
    let smallDigits: NSFont
    let columns: NSParagraphStyle
    let trackStyle: NSParagraphStyle
    let titleStyle: NSParagraphStyle
    let hasAnyPeriod: Bool

    init(_ rows: [TrayRow]) {
        let font = NSFont.menuFont(ofSize: 0)
        let bold = NSFont.boldSystemFont(ofSize: font.pointSize)
        let trackFont = NSFont.systemFont(ofSize: max(11.5, font.pointSize - 1.5), weight: .medium)
        let labelFont = NSFont.monospacedDigitSystemFont(
            ofSize: max(12, font.pointSize - 1), weight: .medium)
        let digits = NSFont.monospacedDigitSystemFont(ofSize: font.pointSize, weight: .regular)
        let barFont = NSFont.systemFont(ofSize: 10.5, weight: .regular)
        let smallSize = max(11, font.pointSize - 2)
        let smallDigits = NSFont.monospacedDigitSystemFont(ofSize: smallSize, weight: .regular)

        let details = rows.filter { $0.kind == "detail" }
        let tracks = rows.filter { $0.kind == "track" }
        let titles = rows.filter { $0.kind == "title" }

        let labelMaxW = details.compactMap { $0.label }.map { trayWidth($0, labelFont) }.max() ?? 0
        let numberMaxW = max(
            trayWidth("100%", digits),
            details.map { trayWidth($0.left?.percent ?? "—", digits) }.max() ?? 0
        )
        let barW = trayWidth(String(repeating: trayCell, count: trayCells), barFont)
        let periodMaxW = details.compactMap { $0.period }.map { trayWidth($0, smallDigits) }.max() ?? 0
        let hasPeriod = periodMaxW > 0

        let percentEnds = ceil(trayDetailIndent + labelMaxW + 10 + numberMaxW) + 1
        let barStarts = ceil(percentEnds + 8)
        let periodStarts = ceil(barStarts + barW + 10)

        var stops: [NSTextTab] = [
            NSTextTab(textAlignment: .right, location: percentEnds),
            NSTextTab(textAlignment: .left, location: barStarts),
        ]
        if hasPeriod {
            stops.append(NSTextTab(textAlignment: .left, location: periodStarts))
        }

        let detailRightEdge = hasPeriod
            ? ceil(periodStarts + periodMaxW)
            : ceil(barStarts + barW)
        let trackRightEdge = tracks.compactMap { $0.name }.map {
            ceil(trayTrackIndent + trayWidth($0, trackFont))
        }.max() ?? 0

        var titleMaxRight = max(detailRightEdge, trackRightEdge)
        for t in titles {
            var leftW = trayWidth(t.client ?? "", bold)
            if let name = t.name { leftW += trayWidth(" · " + name, font) }
            if let plan = t.plan { leftW += trayWidth(plan, font) }
            if t.current == true { leftW += trayWidth(" ✓", font) }
            if let refreshed = t.refreshedAt {
                let refW = trayWidth(refreshed, smallDigits)
                titleMaxRight = max(titleMaxRight, ceil(leftW + 20 + refW))
            } else {
                titleMaxRight = max(titleMaxRight, ceil(leftW))
            }
        }

        let colStyle = NSMutableParagraphStyle()
        colStyle.firstLineHeadIndent = trayDetailIndent
        colStyle.headIndent = trayDetailIndent
        colStyle.tabStops = stops
        colStyle.lineBreakMode = .byClipping

        let trkStyle = NSMutableParagraphStyle()
        trkStyle.firstLineHeadIndent = trayTrackIndent
        trkStyle.headIndent = trayTrackIndent
        trkStyle.lineBreakMode = .byClipping

        let ttlStyle = NSMutableParagraphStyle()
        ttlStyle.tabStops = [NSTextTab(textAlignment: .right, location: titleMaxRight)]
        ttlStyle.lineBreakMode = .byClipping

        self.font = font
        self.bold = bold
        self.trackFont = trackFont
        self.labelFont = labelFont
        self.digits = digits
        self.barFont = barFont
        self.smallDigits = smallDigits
        self.columns = colStyle
        self.trackStyle = trkStyle
        self.titleStyle = ttlStyle
        self.hasAnyPeriod = hasPeriod
    }

    /// What `row` is drawn as, nothing where it is drawn as its text.
    func drawn(_ row: TrayRow) -> NSAttributedString? {
        switch row.kind {
        case "title": return title(row)
        case "track": return track(row)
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
            add(plan, font, .secondaryLabelColor)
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

    private func track(_ row: TrayRow) -> NSAttributedString {
        let text = NSMutableAttributedString(
            string: row.name ?? "",
            attributes: [
                .font: trackFont,
                .foregroundColor: NSColor.secondaryLabelColor,
                .paragraphStyle: trackStyle,
            ]
        )
        return text
    }

    private func detail(_ row: TrayRow) -> NSAttributedString {
        let text = NSMutableAttributedString()
        func add(_ string: String, _ font: NSFont, _ color: NSColor? = nil) {
            var attributes: [NSAttributedString.Key: Any] = [.font: font]
            if let color = color {
                attributes[.foregroundColor] = color
            }
            text.append(NSAttributedString(string: string, attributes: attributes))
        }
        add(row.label ?? "", labelFont, .secondaryLabelColor)
        add("\t", font)
        if let left = row.left {
            // Leave normal percentage and normal filled bar foregroundColor unset (`nil`)
            // so AppKit natively inverts them to white when the menu row is highlighted.
            add(left.percent, digits, nil)
            add("\t", font)
            let filled = min(max(left.filled, 0), trayCells)
            let tone: NSColor? =
                left.tone == "red" ? .systemRed : left.tone == "orange" ? .systemOrange : nil
            add(String(repeating: trayCell, count: filled), barFont, tone)
            add(String(repeating: trayCell, count: trayCells - filled), barFont, .tertiaryLabelColor)
            if let range = row.period, hasAnyPeriod {
                add("\t", font)
                add(range, smallDigits, .secondaryLabelColor)
            }
        } else {
            add("—", digits, .secondaryLabelColor)
            if let range = row.period, hasAnyPeriod {
                add("\t\t", font)
                add(range, smallDigits, .secondaryLabelColor)
            }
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
        if row.kind == "separator" || item.isSeparatorItem {
            continue
        }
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
