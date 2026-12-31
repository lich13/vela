import AppKit
import SwiftUI

// MARK: - View model

// What Rust derives in `quick_macos.rs` and `quick_model.rs`; `quick_macos/tests.rs`
// holds the two sides to the same fields.

struct FreezeStageModel: Codable, Equatable, Identifiable {
    var id: String { name }
    let name: String
    let count: Int
}

struct FreezeCardModel: Codable, Equatable {
    let tone: String
    let label: String
    let buttonLabel: String
    let frozen: Bool
    let disabled: Bool
    let stages: [FreezeStageModel]
}

struct ClientTabModel: Codable, Equatable, Identifiable {
    let id: String
    let label: String
    let selected: Bool
    let state: String?
}

struct AbsentModel: Codable, Equatable {
    let title: String
    let detail: String?
    let busy: Bool
    let retry: Bool
}

struct InstanceTabModel: Codable, Equatable, Identifiable {
    let id: String
    let label: String
    let selected: Bool
}

struct LongWaitModel: Codable, Equatable, Identifiable {
    var id: String { requestId }
    let requestId: String
    let startedAt: UInt64
    let providerName: String
    let model: String
    let startedAtText: String
    let phaseText: String
    let timingText: String
    let cancelling: Bool
    let receivedText: String?
    let rateText: String?
}

struct QuotaPlanRowModel: Codable, Equatable, Identifiable {
    let id: Int
    let name: String
    let resetText: String?
    let resetTitle: String?
    let remainingText: String
    let usedText: String
    let totalText: String
}

struct QuotaSubscriptionDetailModel: Codable, Equatable, Identifiable {
    let id: Int
    let title: String
    let statusBadge: String?
    let expiresText: String?
    let unitBadge: String?
    let plans: [QuotaPlanRowModel]
}

struct QuotaUsageRowModel: Codable, Equatable, Identifiable {
    var id: String { label }
    let label: String
    let requests: String
    let tokens: String
    let cost: String
}

struct QuotaDetailModel: Codable, Equatable {
    let keyOnlyBanner: String?
    let headline: String
    let sourceLabel: String?
    let updatedTime: String?
    let updatedTitle: String?
    let keyWarning: String?
    let errorText: String?
    let subscriptions: [QuotaSubscriptionDetailModel]
    let standaloneUnit: String?
    let standalonePlans: [QuotaPlanRowModel]
    let expiryText: String?
    let usageRows: [QuotaUsageRowModel]
}

struct QuotaCardModel: Codable, Equatable {
    let tone: String
    let subscriptionLabel: String?
    let compactValue: String
    let headline: String
    let refreshDisabled: Bool
    let loading: Bool
    let hasError: Bool
    let refreshTitle: String
    let detail: QuotaDetailModel
}

struct ProviderCardModel: Codable, Equatable, Identifiable {
    let id: String
    let name: String
    let priority: String?
    let lastSuccessful: Bool
    let specialOnly: Bool
    let selected: Bool
    let selectLabel: String
    let handoffStatus: String?
    let runtimeAlert: String?
    let faultEventId: String?
    let faultProviderId: String?
    let canReset: Bool?
    let showCodexPolicies: Bool
    let showNewThreads: Bool
    let handoffAfterCompaction: Bool
    let takeNewThreads: Bool
    let concurrencyLabel: String
    let maxConcurrency: UInt32
    let rpmLabel: String
    let maxRpm: UInt32
    let queued: Bool
    let queueLabel: String
    let canMoveUp: Bool
    let canMoveDown: Bool
    let quotaOff: Bool
    let quota: QuotaCardModel
}

struct GatewayCardModel: Codable, Equatable {
    let clientId: String
    let revision: String
    let running: Bool
    let statusLabel: String
    let mode: String
    let modeLabel: String
    let powerLabel: String
    let waitingBadge: String?
    let longWaits: [LongWaitModel]
    let providers: [ProviderCardModel]
    let unattached: String?
    let powerBlocked: String?
}

struct ControlsCardModel: Codable, Equatable {
    let powerError: String?
    let showClamshell: Bool
    let clamshellEnabled: Bool
    let clamshellDisabled: Bool
    let clamshellReadError: String?
    let quitBusy: String?
}

struct SpeedDialModel: Codable, Equatable, Identifiable {
    let id: String
    let label: String
    let reading: String
    let unit: String
    let exact: String
    let level: Double
}

struct SpeedMarkModel: Codable, Equatable {
    let label: String
    let level: Double
}

struct SpeedCardModel: Codable, Equatable {
    let total: SpeedDialModel
    let marks: [SpeedMarkModel]
    let clients: [SpeedDialModel]
    let idle: Bool
    let read: Bool
}

struct QuickPanelViewModel: Codable, Equatable {
    let language: String
    let appearanceMode: String
    let pinned: Bool
    let busy: Bool
    let switching: Bool
    let freeze: FreezeCardModel
    let clients: [ClientTabModel]
    let selectedClient: String?
    let errorBanner: String?
    let noticeBanner: String?
    let standingError: String?
    let gateway: GatewayCardModel?
    let absent: AbsentModel?
    let controls: ControlsCardModel
    let limitError: String?
    let limitCloseSeq: UInt64
    let orderBackSeq: UInt64
    let instances: [InstanceTabModel]
    let remote: Bool
    let speed: SpeedCardModel?

    /// Until Rust has told the first one.
    static let placeholder = QuickPanelViewModel(
        language: "",
        appearanceMode: "system",
        pinned: false,
        busy: false,
        switching: false,
        freeze: FreezeCardModel(
            tone: "neutral",
            label: t("读取状态"),
            buttonLabel: t("全局冻结"),
            frozen: false,
            disabled: true,
            stages: []
        ),
        clients: [],
        selectedClient: nil,
        errorBanner: nil,
        noticeBanner: nil,
        standingError: nil,
        gateway: nil,
        absent: AbsentModel(title: t("正在读取供应商…"), detail: nil, busy: true, retry: false),
        controls: ControlsCardModel(
            powerError: nil,
            showClamshell: false,
            clamshellEnabled: false,
            clamshellDisabled: true,
            clamshellReadError: nil,
            quitBusy: nil
        ),
        limitError: nil,
        limitCloseSeq: 0,
        orderBackSeq: 0,
        instances: [],
        remote: false,
        speed: nil
    )
}

// MARK: - Look

/// The panel's colours: the system's greys and its accent, and the platforms'
/// own for a dot or a name. The same as `src/styles/tokens.css`, laid thin
/// enough for the window's material to be seen through.
struct QuickPalette: Equatable {
    let isDark: Bool
    /// The accent as text, and as the ground of a button with `onAccent` on it.
    let accent: Color
    let accentFill: Color
    let onAccent: Color

    init(isDark: Bool, accent system: NSColor = .controlAccentColor) {
        self.isDark = isDark
        var named = system
        NSAppearance(named: isDark ? .darkAqua : .aqua)?.performAsCurrentDrawingAppearance {
            named = system.usingColorSpace(.sRGB) ?? NSColor(srgbRed: 0, green: 0.48, blue: 1, alpha: 1)
        }
        let color = Tone(named)
        let grounds: [Tone] = isDark
            ? [Tone(0x2A2A2B), Tone(0x3A3A3C)]
            : [Tone(0xF2F2F4), Tone(0xFFFFFF)]
        accent = color.towards(isDark ? .white : .black) { tone in
            grounds.allSatisfy {
                tone.contrast($0) >= 4.5 && tone.contrast(tone.mixed(0.13, over: $0)) >= 4.5
            }
        }.color
        // A colour already light, like yellow, keeps its look under dark text.
        let light = color.luminance > 0.4
        accentFill = (light ? color : color.towards(.black) { $0.contrast(.white) >= 4.5 }).color
        onAccent = light ? Self.hex(0x1D1D1F) : .white
    }

    private func pick(_ light: UInt32, _ dark: UInt32) -> Color { Self.hex(isDark ? dark : light) }
    private func veil(_ light: Double, _ dark: Double) -> Color {
        isDark ? Color.white.opacity(dark) : Color.black.opacity(light)
    }

    /// Over the material, to steady what is read on it.
    var ground: Color { isDark ? Self.hex(0x232324, 0.42) : Self.hex(0xF4F4F6, 0.50) }
    /// What stands in front of the panel: a sheet, a passing message.
    var raised: Color { pick(0xFFFFFF, 0x323234) }
    var group: Color { isDark ? Color.white.opacity(0.065) : Color.white.opacity(0.72) }
    var field: Color { isDark ? Color.black.opacity(0.22) : Color.white }
    var control: Color { veil(0.06, 0.10) }
    var hover: Color { veil(0.05, 0.07) }
    var segment: Color { pick(0xFFFFFF, 0x636367) }
    var line: Color { veil(0.09, 0.10) }
    var lineStrong: Color { veil(0.20, 0.22) }
    var ink: Color { pick(0x1D1D1F, 0xECECEC) }
    var muted: Color { pick(0x5A5A61, 0xABABB0) }

    var accentSoft: Color { accent.opacity(isDark ? 0.20 : 0.11) }
    var success: Color { pick(0x1A7433, 0x34D058) }
    var warning: Color { pick(0x8F5300, 0xFFAB2E) }
    var error: Color { pick(0xC4222B, 0xFF7369) }
    var ice: Color { pick(0x0B6B7D, 0x4CC9DE) }

    func client(_ id: String) -> Color {
        switch id {
        case "claude": return pick(0xA8431A, 0xF0935F)
        case "agy": return pick(0x7439BD, 0xC192FF)
        case "grok": return pick(0x725800, 0xF2CF3D)
        case "dsh": return pick(0x2858C4, 0x7FB0FF)
        case "pi": return pick(0xAD2467, 0xFF8BBD)
        default: return pick(0x0B6B7D, 0x4CC9DE)
        }
    }

    /// A balance is plain text until there is something to see to.
    func quota(_ tone: String) -> Color {
        switch tone {
        case "good", "normal": return ink
        case "warn": return warning
        case "critical": return error
        default: return muted
        }
    }

    static func hex(_ value: UInt32, _ alpha: Double = 1) -> Color { Tone(value).color.opacity(alpha) }

    /// A colour as three numbers, to tell how it reads on another.
    private struct Tone {
        let r: Double, g: Double, b: Double

        static let white = Tone(0xFFFFFF)
        static let black = Tone(0x000000)

        init(r: Double, g: Double, b: Double) {
            (self.r, self.g, self.b) = (r, g, b)
        }
        init(_ hex: UInt32) {
            self.init(
                r: Double((hex >> 16) & 0xFF) / 255,
                g: Double((hex >> 8) & 0xFF) / 255,
                b: Double(hex & 0xFF) / 255
            )
        }
        init(_ color: NSColor) {
            self.init(r: color.redComponent, g: color.greenComponent, b: color.blueComponent)
        }

        var color: Color { Color(.sRGB, red: r, green: g, blue: b, opacity: 1) }
        var luminance: Double {
            func linear(_ v: Double) -> Double {
                v <= 0.04045 ? v / 12.92 : pow((v + 0.055) / 1.055, 2.4)
            }
            return 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
        }
        func contrast(_ other: Tone) -> Double {
            let (a, b) = (luminance, other.luminance)
            return (max(a, b) + 0.05) / (min(a, b) + 0.05)
        }
        func mixed(_ share: Double, over other: Tone) -> Tone {
            Tone(
                r: r * share + other.r * (1 - share),
                g: g * share + other.g * (1 - share),
                b: b * share + other.b * (1 - share)
            )
        }
        /// This colour moved towards `end` only as far as it has to be.
        func towards(_ end: Tone, until reads: (Tone) -> Bool) -> Tone {
            for step in 0..<50 {
                let next = mixed(1 - Double(step) * 0.02, over: end)
                if reads(next) { return next }
            }
            return end
        }
    }
}

extension Font {
    /// The panel's sizes of type: 11, 12, 13, 15 and 20, and no other.
    static func panel(_ size: PanelType, _ weight: Font.Weight = .regular) -> Font {
        .system(size: size.rawValue, weight: weight)
    }
}

enum PanelType: CGFloat {
    case xs = 11, sm = 12, md = 13, lg = 15, xl = 20
}

private enum Metric {
    static let width: CGFloat = 440
    static let inset: CGFloat = 12
    static let small: CGFloat = 6
    static let medium: CGFloat = 10
    static let large: CGFloat = 12
}

/// A control as the system draws it in a panel: quiet until the pointer is
/// over it, filled where it is to be found at once.
struct PanelButton: ButtonStyle {
    enum Kind { case quiet, filled, tinted, primary }
    let palette: QuickPalette
    var kind: Kind = .quiet
    var height: CGFloat = 24
    /// Square for an icon alone; otherwise as wide as the label asks.
    var width: CGFloat?
    var padding: CGFloat = 8

    func makeBody(configuration: Configuration) -> some View {
        Drawn(style: self, configuration: configuration)
    }

    private struct Drawn: View {
        let style: PanelButton
        let configuration: ButtonStyle.Configuration
        @Environment(\.isEnabled) private var isEnabled
        @State private var hovering = false

        private var ground: Color {
            switch style.kind {
            case .quiet: return hovering && isEnabled ? style.palette.hover : .clear
            case .filled: return style.palette.control
            case .tinted: return style.palette.accentSoft
            case .primary: return style.palette.accentFill
            }
        }

        var body: some View {
            configuration.label
                .lineLimit(1)
                .padding(.horizontal, style.width == nil ? style.padding : 0)
                .frame(width: style.width, height: style.height)
                .background(RoundedRectangle(cornerRadius: Metric.small, style: .continuous).fill(ground))
                .overlay(
                    RoundedRectangle(cornerRadius: Metric.small, style: .continuous)
                        .fill(hovering && isEnabled && style.kind != .quiet ? style.palette.hover : .clear)
                )
                .opacity(isEnabled ? (configuration.isPressed ? 0.7 : 1) : 0.45)
                .contentShape(Rectangle())
                .onHover { hovering = $0 }
        }
    }
}

private struct Panelled: ViewModifier {
    let palette: QuickPalette

    func body(content: Content) -> some View {
        content
            .background(RoundedRectangle(cornerRadius: Metric.medium, style: .continuous).fill(palette.group))
            .overlay(
                RoundedRectangle(cornerRadius: Metric.medium, style: .continuous)
                    .strokeBorder(palette.line, lineWidth: 0.5)
            )
    }
}

private extension View {
    /// Lays what belongs together on one ground.
    func grouped(_ palette: QuickPalette) -> some View { modifier(Panelled(palette: palette)) }
}

/// A few choices side by side, the chosen one raised.
struct PanelSegments<Choice: Identifiable & Equatable, Label: View>: View {
    let choices: [Choice]
    let chosen: Choice.ID?
    /// On either side of each label.
    let padding: CGFloat
    let palette: QuickPalette
    let choose: (Choice.ID) -> Void
    @ViewBuilder let label: (Choice) -> Label

    var body: some View {
        HStack(spacing: 2) {
            ForEach(choices) { choice in
                let on = choice.id == chosen
                Button(action: { choose(choice.id) }) {
                    label(choice)
                        .padding(.horizontal, padding)
                        .frame(maxHeight: .infinity)
                        .background(
                            RoundedRectangle(cornerRadius: 5, style: .continuous)
                                .fill(on ? palette.segment : .clear)
                                .shadow(color: .black.opacity(on ? 0.16 : 0), radius: 1, y: 0.5)
                        )
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(on ? .isSelected : [])
            }
        }
        .padding(2)
        .background(RoundedRectangle(cornerRadius: 7, style: .continuous).fill(palette.control))
    }
}

/// The system's switch, but one that shows its colour in a panel that was
/// pinned and has not the focus.
struct PanelSwitch: ToggleStyle {
    let palette: QuickPalette
    var height: CGFloat = 20
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeBody(configuration: Configuration) -> some View {
        Button(action: { configuration.isOn.toggle() }) {
            Capsule()
                .fill(configuration.isOn ? palette.accentFill : palette.lineStrong)
                .overlay(
                    Circle()
                        .fill(Color.white)
                        .shadow(color: .black.opacity(0.22), radius: 1, y: 0.5)
                        .padding(1.5),
                    alignment: configuration.isOn ? .trailing : .leading
                )
                .frame(width: height * 1.7, height: height)
                .animation(reduceMotion ? nil : .easeOut(duration: 0.15), value: configuration.isOn)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .opacity(isEnabled ? 1 : 0.45)
        .accessibilityRepresentation { Toggle(isOn: configuration.$isOn) { configuration.label } }
    }
}

// MARK: - Store

struct LimitDraft: Equatable {
    let instanceId: String
    let clientId: String
    let providerId: String
    let providerName: String
    let kind: String // "concurrency" | "rpm"
    let value: String
    var expectedRevision: String?
}

/// A row being dragged: how far the pointer took it, and the place it has now.
struct DragSession: Equatable {
    let instanceId: String
    let clientId: String
    let id: String
    let ids: [String]
    let expectedRevision: String
    var offset: CGFloat = 0
    var target: Int

    var from: Int { ids.firstIndex(of: id) ?? 0 }
    var moved: [String] {
        var ids = ids
        ids.insert(ids.remove(at: from), at: target)
        return ids
    }
}

/// What the panel is made of from top to bottom, each as high as it wants to
/// be. Only the middle gives way, and scrolls, where the screen ends. The
/// sheet lies over the others.
enum PanelPart: Hashable {
    case top, middle, margin, bottom, sheet
}

struct PanelPartHeights: PreferenceKey {
    static var defaultValue: [PanelPart: CGFloat] = [:]
    static func reduce(value: inout [PanelPart: CGFloat], nextValue: () -> [PanelPart: CGFloat]) {
        value.merge(nextValue()) { $1 }
    }
}

/// Row heights as laid out, by provider: rows differ, so a drag goes by each.
struct ProviderRowHeights: PreferenceKey {
    static var defaultValue: [String: CGFloat] = [:]
    static func reduce(value: inout [String: CGFloat], nextValue: () -> [String: CGFloat]) {
        value.merge(nextValue()) { $1 }
    }
}

private extension View {
    func measured<Key: Hashable, P: PreferenceKey>(_ key: Key, _ preference: P.Type) -> some View
    where P.Value == [Key: CGFloat] {
        background(
            GeometryReader { geo in
                Color.clear.preference(key: P.self, value: [key: geo.size.height])
            }
        )
    }
}

/// How high the panel is to be.
enum PanelFit {
    static let least: CGFloat = 200
    static let leastWithDetail: CGFloat = 440
    static let most: CGFloat = 860

    /// `wanted` by the content, on a screen with `room` for it. What comes in
    /// by itself makes the panel higher and never lower: what is under the
    /// pointer is not to move away. `anew` is when the user changed what is
    /// shown.
    static func height(wanted: CGFloat, shown: CGFloat, room: CGFloat, anew: Bool) -> CGFloat {
        let ceiling = min(most, room)
        let fitting = min(max(wanted, least), ceiling)
        return anew ? fitting : max(fitting, min(shown, ceiling))
    }
}

final class QuickPanelStore: ObservableObject {
    @Published var decodeFailed = false
    @Published private(set) var model: QuickPanelViewModel = .placeholder
    @Published private(set) var light = QuickPalette(isDark: false)
    @Published private(set) var dark = QuickPalette(isDark: true)
    @Published var limit: LimitDraft?
    @Published var detailId: String?
    @Published var usageOpen = false
    @Published var waitsOpen = false
    @Published var drag: DragSession?
    /// The rows the user opened.
    @Published private var rows: Set<String> = []
    /// The dials stay once something was spent, until the panel is up again
    /// and nothing is.
    @Published private(set) var dialsShown = false
    /// Nothing was read since the panel is up.
    private var opened = true
    /// Escape was pressed, and the button is still down.
    private var dragCancelled = false
    /// The order just dropped, until the gateway tells its own.
    @Published private var dropped: (ids: [String], revision: String)?

    /// Not published: heights alone must not draw anything again.
    var rowHeights: [String: CGFloat] = [:]
    /// As high as everything in the panel wants to be.
    private(set) var wanted: CGFloat = 0
    /// The panel is to be fitted anew once what the user asked for is there.
    private(set) var refit = false

    var sendAction: (([String: Any]) -> Void)?
    var onFit: (() -> Void)?

    var instanceId: String {
        model.instances.first(where: { $0.selected })?.id ?? "local"
    }
    var clientId: String { model.gateway?.clientId ?? model.selectedClient ?? "" }

    var providers: [ProviderCardModel] {
        guard let gateway = model.gateway else { return [] }
        guard let dropped = dropped, dropped.revision == gateway.revision else { return gateway.providers }
        let known = Dictionary(gateway.providers.map { ($0.id, $0) }) { $1 }
        let ordered = dropped.ids.compactMap { known[$0] }
        return ordered.count == gateway.providers.count ? ordered : gateway.providers
    }

    func apply(_ next: QuickPanelViewModel) {
        let before = model
        let shownBefore = instanceId
        model = next
        let changed = before.selectedClient != next.selectedClient || shownBefore != instanceId
        if changed {
            limit = nil
            detailId = nil
            drag = nil
            dropped = nil
            waitsOpen = false
            refit = true
        }
        if shownBefore != instanceId { dialsShown = false }
        if let speed = next.speed, speed.read {
            if !speed.idle {
                dialsShown = true
            } else if opened && dialsShown {
                dialsShown = false
                refit = true
            }
            opened = false
        }
        if next.limitCloseSeq != before.limitCloseSeq {
            limit = nil
        } else if limit != nil, let error = next.limitError, error != before.limitError {
            // Tried again, it is tried against the gateway as it is by then.
            limit?.expectedRevision = nil
        }
        // Nothing can be done to a provider that is not there.
        if next.gateway == nil {
            limit = nil
            dropped = nil
        }
        if let drag = drag, drag.expectedRevision != next.gateway?.revision { self.drag = nil }
        // Not taken, the order is the gateway's again. Taken, it stays until
        // the gateway tells it: a server does so only when it is next read.
        if next.orderBackSeq != before.orderBackSeq { dropped = nil }
        // The detail goes with the provider, and with its quota once turned off.
        if let id = detailId, next.gateway?.providers.contains(where: { $0.id == id && !$0.quotaOff }) != true {
            detailId = nil
            refit = true
        }
    }

    /// Whether what the user asked to see is there to be fitted to.
    var settled: Bool { model.absent?.busy != true }

    func measured(_ parts: [PanelPart: CGFloat]) {
        let sheet = parts[.sheet].map { max($0, PanelFit.leastWithDetail) } ?? 0
        let height = max(sheet, parts.filter { $0.key != .sheet }.values.reduce(0, +))
        guard abs(height - wanted) >= 0.5 else { return }
        wanted = height
        // Not from within the pass that measured it.
        DispatchQueue.main.async { [weak self] in self?.onFit?() }
    }
    func askRefit() {
        refit = true
        onFit?()
    }
    func didRefit() { refit = false }

    func takeAccent() {
        light = QuickPalette(isDark: false)
        dark = QuickPalette(isDark: true)
    }

    func isOpen(_ provider: ProviderCardModel) -> Bool { rows.contains(provider.id) }
    func toggle(_ provider: ProviderCardModel) {
        if rows.remove(provider.id) == nil { rows.insert(provider.id) }
        askRefit()
    }

    func showDetail(_ id: String?) {
        usageOpen = false
        detailId = id
        askRefit()
    }

    func openLimit(_ provider: ProviderCardModel, _ kind: String) {
        dispatch("clearLimitError")
        limit = LimitDraft(
            instanceId: instanceId,
            clientId: clientId,
            providerId: provider.id,
            providerName: provider.name,
            kind: kind,
            value: String(kind == "rpm" ? provider.maxRpm : provider.maxConcurrency),
            expectedRevision: model.gateway?.revision
        )
    }
    func closeLimit() {
        limit = nil
        dispatch("clearLimitError")
    }

    // MARK: Order

    func dragged(_ id: String, by offset: CGFloat) {
        guard let gateway = model.gateway, !model.busy, !dragCancelled else { return }
        var session = drag ?? DragSession(
            instanceId: instanceId,
            clientId: gateway.clientId,
            id: id,
            ids: providers.map(\.id),
            expectedRevision: gateway.revision,
            target: 0
        )
        guard session.id == id else { return }
        session.offset = offset
        // A neighbour gives way once the row is half over it.
        let from = session.from
        let passing = offset >= 0
            ? Array(session.ids[(from + 1)...])
            : session.ids[..<from].reversed()
        var passed: CGFloat = 0
        var target = from
        for id in passing {
            let height = rowHeights[id] ?? 38
            guard abs(offset) > passed + height / 2 else { break }
            passed += height
            target += offset >= 0 ? 1 : -1
        }
        session.target = target
        drag = session
    }

    /// Where a row stands while another is dragged past it.
    func shift(of id: String) -> CGFloat {
        guard let drag = drag else { return 0 }
        if id == drag.id { return drag.offset }
        guard let index = drag.ids.firstIndex(of: id) else { return 0 }
        let height = rowHeights[drag.id] ?? 38
        if index > drag.from && index <= drag.target { return -height }
        if index < drag.from && index >= drag.target { return height }
        return 0
    }

    func drop() {
        dragCancelled = false
        guard let session = drag else { return }
        drag = nil
        guard session.moved != session.ids else { return }
        reorder(session.moved, session.expectedRevision, session.instanceId, session.clientId)
    }

    func moveToFront(_ id: String) {
        guard let from = providers.firstIndex(where: { $0.id == id }), from > 0 else { return }
        move(id, by: -from)
    }

    func move(_ id: String, by step: Int) {
        guard let gateway = model.gateway else { return }
        var ids = providers.map(\.id)
        guard let from = ids.firstIndex(of: id), ids.indices.contains(from + step) else { return }
        ids.insert(ids.remove(at: from), at: from + step)
        reorder(ids, gateway.revision, instanceId, gateway.clientId)
    }

    private func reorder(_ ids: [String], _ revision: String, _ instance: String, _ client: String) {
        dropped = (ids, revision)
        sendAction?([
            "op": "reorderProviders",
            "ids": ids,
            "expectedRevision": revision,
            "instanceId": instance,
            "clientId": client,
        ])
    }

    // MARK: Actions

    func handleEscape() -> Bool {
        if drag != nil {
            drag = nil
            dragCancelled = true
        } else if detailId != nil {
            showDetail(nil)
        } else if limit != nil {
            closeLimit()
        } else {
            return false
        }
        return true
    }

    func resetTransient() {
        drag = nil
        dragCancelled = false
        dropped = nil
        detailId = nil
        limit = nil
        rows = []
        waitsOpen = false
        opened = true
        refit = true
    }

    func dispatch(_ op: String, _ more: [String: Any] = [:]) {
        sendAction?(more.merging(["op": op]) { mine, _ in mine })
    }

    /// Acts on the gateway shown, which the action names: one that comes late
    /// is not to reach the next.
    func act(_ op: String, _ more: [String: Any] = [:]) {
        dispatch(op, more.merging(["instanceId": instanceId, "clientId": clientId]) { mine, _ in mine })
    }

    func openMain(_ page: String, _ more: [String: Any] = [:]) {
        dispatch("openMain", more.merging(["page": page]) { mine, _ in mine })
    }
}

// MARK: - Menus

struct QuickPopupItemSpec {
    var title = ""
    var checked = false
    var enabled = true
    var action: () -> Void = {}

    static let separator = QuickPopupItemSpec()
}

private final class QuickPopupActionTarget: NSObject {
    let handler: () -> Void

    init(_ handler: @escaping () -> Void) {
        self.handler = handler
    }

    @objc func invoke(_ sender: NSMenuItem) {
        handler()
    }
}

/// Opens a menu of AppKit's over a view of SwiftUI's: one that is this panel's
/// own child, so that the panel does not take it for a click elsewhere.
final class QuickMenuHostView: NSView {
    enum Click { case left, right }
    var isEnabled = true
    var opens: Click = .left
    var accessibilityTitle = ""
    var items: () -> [QuickPopupItemSpec] = { [] }

    override func hitTest(_ point: NSPoint) -> NSView? {
        guard let superview = superview, isEnabled, bounds.contains(convert(point, from: superview)) else {
            return nil
        }
        // What lies below keeps every click but the one asked for.
        if opens == .right {
            guard let event = NSApp.currentEvent, asksForContextMenu(event) else { return nil }
        }
        return self
    }

    private func asksForContextMenu(_ event: NSEvent) -> Bool {
        event.type == .rightMouseDown
            || (event.type == .leftMouseDown && event.modifierFlags.contains(.control))
    }

    override func mouseDown(with event: NSEvent) {
        if opens == .left {
            presentBelow()
        } else {
            presentMenu(at: convert(event.locationInWindow, from: nil))
        }
    }

    override func rightMouseDown(with event: NSEvent) {
        guard opens == .right else {
            super.rightMouseDown(with: event)
            return
        }
        presentMenu(at: convert(event.locationInWindow, from: nil))
    }

    override func isAccessibilityElement() -> Bool { opens == .left }
    override func accessibilityRole() -> NSAccessibility.Role? { opens == .left ? .popUpButton : nil }
    override func accessibilityLabel() -> String? { opens == .left ? accessibilityTitle : nil }
    override func isAccessibilityEnabled() -> Bool { isEnabled }

    override func accessibilityPerformPress() -> Bool {
        guard opens == .left, isEnabled else { return false }
        presentBelow()
        return true
    }

    private func presentBelow() {
        presentMenu(at: NSPoint(x: 0, y: isFlipped ? bounds.maxY + 4 : -4))
    }

    private func presentMenu(at point: NSPoint) {
        let specs = items()
        guard isEnabled, !specs.isEmpty else { return }
        let menu = NSMenu()
        menu.autoenablesItems = false
        menu.appearance = window?.effectiveAppearance
        for spec in specs {
            guard !spec.title.isEmpty else {
                menu.addItem(.separator())
                continue
            }
            let target = QuickPopupActionTarget(spec.action)
            let item = NSMenuItem(
                title: spec.title,
                action: #selector(QuickPopupActionTarget.invoke(_:)),
                keyEquivalent: ""
            )
            item.target = target
            item.representedObject = target
            item.state = spec.checked ? .on : .off
            item.isEnabled = spec.enabled
            menu.addItem(item)
        }
        QuickPanelController.shared.beginMenuTracking()
        defer { QuickPanelController.shared.endMenuTracking() }
        menu.popUp(positioning: nil, at: point, in: self)
    }
}

struct QuickPopupMenuOverlay: NSViewRepresentable {
    let isEnabled: Bool
    let opens: QuickMenuHostView.Click
    let accessibilityTitle: String
    let items: () -> [QuickPopupItemSpec]

    func makeNSView(context: Context) -> QuickMenuHostView {
        let view = QuickMenuHostView()
        updateNSView(view, context: context)
        return view
    }

    func updateNSView(_ view: QuickMenuHostView, context: Context) {
        view.isEnabled = isEnabled
        view.opens = opens
        view.accessibilityTitle = accessibilityTitle
        view.items = items
    }
}

// MARK: - Material and icons

/// What lies behind the panel, seen through it.
struct VisualEffectSurface: NSViewRepresentable {
    let isDark: Bool

    func makeNSView(context: Context) -> NSVisualEffectView {
        let view = NSVisualEffectView()
        view.blendingMode = .behindWindow
        view.state = .active
        // The window server rounds it by this, not by the shape SwiftUI clips to.
        let radius = Metric.large
        let side = radius * 2 + 1
        let mask = NSImage(size: NSSize(width: side, height: side), flipped: false) { rect in
            NSBezierPath(roundedRect: rect, xRadius: radius, yRadius: radius).fill()
            return true
        }
        mask.capInsets = NSEdgeInsets(top: radius, left: radius, bottom: radius, right: radius)
        mask.resizingMode = .stretch
        view.maskImage = mask
        return view
    }

    func updateNSView(_ view: NSVisualEffectView, context: Context) {
        view.material = isDark ? .hudWindow : .popover
    }
}

/// A pulse between two ends, as the main window draws it.
struct ConnectionTestPulseIcon: View {
    let color: Color

    var body: some View {
        ZStack {
            Path { path in
                path.addLines([
                    CGPoint(x: 3, y: 7), CGPoint(x: 4.7, y: 7), CGPoint(x: 6.4, y: 3.5),
                    CGPoint(x: 8.2, y: 10.5), CGPoint(x: 9.9, y: 7), CGPoint(x: 11, y: 7),
                ])
            }
            .stroke(color, style: StrokeStyle(lineWidth: 1.2, lineCap: .round, lineJoin: .round))
            ForEach([1.7, 12.3], id: \.self) { x in
                Circle()
                    .strokeBorder(color, lineWidth: 1)
                    .frame(width: 3, height: 3)
                    .position(x: x, y: 7)
            }
        }
        .frame(width: 14, height: 14)
    }
}

// MARK: - Head of the panel

/// The freeze switch, the instance shown, and the panel's own two buttons.
struct PanelHeader: View, Equatable {
    let store: QuickPanelStore
    let freeze: FreezeCardModel
    let instances: [InstanceTabModel]
    let pinned: Bool
    let busy: Bool
    let palette: QuickPalette

    static func == (a: Self, b: Self) -> Bool {
        a.freeze == b.freeze && a.instances == b.instances && a.pinned == b.pinned
            && a.busy == b.busy && a.palette == b.palette
    }

    private var tone: Color {
        switch freeze.tone {
        case "yellow": return palette.warning
        case "green": return palette.success
        case "ice": return palette.ice
        default: return palette.muted
        }
    }
    private var stages: String {
        freeze.stages.map { "\($0.name) \($0.count)" }.joined(separator: " · ")
    }

    var body: some View {
        HStack(spacing: 6) {
            Circle().fill(tone).frame(width: 7, height: 7)
            Text(freeze.label)
                .font(.panel(.md, .semibold))
                .foregroundColor(freeze.tone == "green" ? palette.ink : tone)
                .fixedSize()
            Text(stages)
                .font(.panel(.xs).monospacedDigit())
                .foregroundColor(palette.muted)
                .lineLimit(1)
                .truncationMode(.tail)
                .frame(maxWidth: .infinity, alignment: .leading)
                .help(stages)
            Button(action: {
                store.dispatch("toggleFreeze", ["instanceId": store.instanceId])
            }) {
                Label(freeze.buttonLabel, systemImage: freeze.frozen ? "play.fill" : "snowflake")
                    .labelStyle(CompactLabel())
                    .font(.panel(.sm, .medium))
                    .foregroundColor(freeze.frozen ? palette.onAccent : palette.ink)
                    // It names a server, as long as that may be.
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .frame(maxWidth: 116)
            }
            .buttonStyle(PanelButton(palette: palette, kind: freeze.frozen ? .primary : .filled))
            .disabled(freeze.disabled)
            .help(freeze.frozen ? t("恢复所有平台的请求") : t("暂存所有平台的新请求，等进行中的请求收尾"))
            .fixedSize()
            if !instances.isEmpty { instanceMenu }
            HStack(spacing: 0) {
                Button(action: { store.dispatch("togglePinned") }) {
                    Image(systemName: pinned ? "pin.fill" : "pin")
                        .font(.panel(.sm, .medium))
                        .foregroundColor(pinned ? palette.accent : palette.muted)
                }
                .buttonStyle(PanelButton(palette: palette, width: 24))
                .accessibilityLabel(pinned ? t("取消固定面板") : t("固定面板"))
                .help(pinned ? t("取消固定面板") : t("固定面板"))
                Button(action: { store.dispatch("closePanel") }) {
                    Image(systemName: "xmark")
                        .font(.panel(.sm, .medium))
                        .foregroundColor(palette.muted)
                }
                .buttonStyle(PanelButton(palette: palette, width: 24))
                .accessibilityLabel(t("关闭快捷面板"))
                .help(t("关闭快捷面板"))
            }
            .padding(.trailing, -4)
        }
        .frame(height: 28)
    }

    private var instanceMenu: some View {
        let shown = instances.first(where: { $0.selected })
        let name = shown?.label ?? ""
        return HStack(spacing: 4) {
            Image(systemName: shown?.id == "local" ? "desktopcomputer" : "server.rack")
                .font(.panel(.xs))
            Text(name)
                .font(.panel(.sm, .medium))
                .lineLimit(1)
                .truncationMode(.tail)
            Image(systemName: "chevron.up.chevron.down")
                .font(.system(size: 8, weight: .semibold))
                .foregroundColor(palette.muted)
        }
        .foregroundColor(palette.ink)
        .padding(.horizontal, 8)
        .frame(height: 24)
        .frame(maxWidth: 116)
        .fixedSize(horizontal: true, vertical: false)
        .background(RoundedRectangle(cornerRadius: Metric.small, style: .continuous).fill(palette.control))
        .accessibilityHidden(true)
        .overlay(
            QuickPopupMenuOverlay(
                isEnabled: !busy,
                opens: .left,
                accessibilityTitle: t("当前实例：\(name)"),
                items: {
                    instances.map { tab in
                        QuickPopupItemSpec(title: tab.label, checked: tab.selected, enabled: !tab.selected) {
                            store.dispatch("selectInstance", ["id": tab.id])
                        }
                    }
                }
            )
        )
        .opacity(busy ? 0.45 : 1)
        .help(name)
    }
}

private struct CompactLabel: LabelStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 4) {
            configuration.icon.imageScale(.small)
            configuration.title
        }
    }
}

/// The platforms, each with a dot that says how its gateway stands.
struct PlatformTabs: View, Equatable {
    let store: QuickPanelStore
    let clients: [ClientTabModel]
    let busy: Bool
    let palette: QuickPalette

    static func == (a: Self, b: Self) -> Bool {
        a.clients == b.clients && a.busy == b.busy && a.palette == b.palette
    }

    /// The room is shared out between the labels, not between the tabs: their
    /// names differ too much in length. Each is as wide as when it is chosen.
    private static func width(_ tab: ClientTabModel) -> CGFloat {
        let font = NSFont.systemFont(ofSize: PanelType.sm.rawValue, weight: .semibold)
        let name = (tab.label as NSString).size(withAttributes: [.font: font]).width
        return name.rounded(.up) + (tab.state == nil ? 0 : 11)
    }

    var body: some View {
        let count = CGFloat(clients.count)
        let room = Metric.width - 2 * Metric.inset - 4 - 2 * (count - 1)
        let spare = room - clients.reduce(0) { $0 + Self.width($1) }
        PanelSegments(
            choices: clients,
            chosen: clients.first(where: { $0.selected })?.id,
            padding: max(2, spare / count / 2),
            palette: palette,
            choose: { store.dispatch("selectClient", ["clientId": $0]) }
        ) { tab in
            HStack(spacing: 5) {
                if let state = tab.state { dot(state, of: tab.id) }
                Text(tab.label)
                    .font(.panel(.sm, tab.selected ? .semibold : .regular))
                    .foregroundColor(tab.selected ? palette.ink : palette.muted)
                    .lineLimit(1)
                    .fixedSize()
            }
            .frame(width: Self.width(tab))
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(tab.label)
            .accessibilityValue(Self.says(tab.state))
            .help([tab.label, Self.says(tab.state)].filter { !$0.isEmpty }.joined(separator: " · "))
        }
        .frame(height: 28)
        .disabled(busy)
        .opacity(busy ? 0.6 : 1)
    }

    private static func says(_ state: String?) -> String {
        switch state {
        case "running": return t("运行中")
        case "piOnly": return t("仅为 pi 运行")
        case "attention": return t("需处理")
        case "frozen": return t("已冻结")
        case "stopped": return t("已停用")
        default: return ""
        }
    }

    @ViewBuilder
    private func dot(_ state: String, of id: String) -> some View {
        switch state {
        case "running":
            Circle().fill(palette.client(id)).frame(width: 6, height: 6)
        case "piOnly":
            Circle().strokeBorder(palette.client(id), lineWidth: 1.6).frame(width: 6, height: 6)
        case "attention":
            Image(systemName: "exclamationmark.circle.fill")
                .font(.system(size: 9, weight: .bold))
                .foregroundColor(palette.warning)
        case "frozen":
            Image(systemName: "snowflake")
                .font(.system(size: 9, weight: .bold))
                .foregroundColor(palette.ice)
        default:
            Circle().fill(palette.muted.opacity(0.4)).frame(width: 6, height: 6)
        }
    }
}

// MARK: - Speed

/// Where a dial's parts stand: its arc runs 240° from the lower left over the
/// top to the lower right, and a level of 0 to 1 is that far along it.
private struct DialGeometry {
    let size: CGSize
    let lineWidth: CGFloat

    var radius: CGFloat { min((size.width - lineWidth) / 2, (size.height - lineWidth) / 1.5) }
    var center: CGPoint { CGPoint(x: size.width / 2, y: lineWidth / 2 + radius) }

    static func angle(_ level: Double) -> CGFloat { CGFloat(150 + 240 * level) * .pi / 180 }

    func point(_ level: Double, inside: CGFloat) -> CGPoint {
        let angle = Self.angle(level)
        let reach = radius - lineWidth / 2 - inside
        return CGPoint(x: center.x + reach * cos(angle), y: center.y + reach * sin(angle))
    }
}

/// A dial's arc and needle, which Core Animation moves by itself: SwiftUI
/// would go over the whole panel for every frame of it.
private struct DialFace: NSViewRepresentable, Equatable {
    let geometry: DialGeometry
    let level: Double
    let redline: Double?
    /// Where the needle begins and ends, in radii, and how wide it begins.
    let needle: (inner: CGFloat, outer: CGFloat, width: CGFloat)
    let tint: Color
    let still: Bool
    let palette: QuickPalette

    static func == (a: Self, b: Self) -> Bool {
        a.level == b.level && a.redline == b.redline && a.tint == b.tint
            && a.still == b.still && a.palette == b.palette
    }

    func makeNSView(context: Context) -> DialFaceView { DialFaceView() }
    func updateNSView(_ view: DialFaceView, context: Context) { view.show(self) }
}

private final class DialFaceView: NSView {
    private let track = CAShapeLayer()
    private let red = CAShapeLayer()
    private let lit = CAShapeLayer()
    private let needle = CAShapeLayer()
    private var level: Double?

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        let face = CALayer()
        // Downwards, as the marks SwiftUI lays over it are placed.
        face.isGeometryFlipped = true
        for arc in [track, red, lit] {
            arc.fillColor = nil
            arc.lineCap = .round
        }
        [track, red, lit, needle].forEach(face.addSublayer)
        layer?.addSublayer(face)
    }

    required init?(coder: NSCoder) { nil }

    func show(_ dial: DialFace) {
        let geometry = dial.geometry
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        if level == nil {
            let arc = CGMutablePath()
            arc.addArc(
                center: geometry.center, radius: geometry.radius,
                startAngle: DialGeometry.angle(0), endAngle: DialGeometry.angle(1), clockwise: false
            )
            for layer in [track, red, lit] {
                layer.path = arc
                layer.lineWidth = geometry.lineWidth
            }
            track.superlayer?.frame = CGRect(origin: .zero, size: geometry.size)
            let (inner, outer, width) = dial.needle
            let blade = CGMutablePath()
            blade.addLines(between: [
                CGPoint(x: geometry.radius * inner, y: width / 2),
                CGPoint(x: geometry.radius * outer, y: 0),
                CGPoint(x: geometry.radius * inner, y: -width / 2),
            ])
            blade.closeSubpath()
            // One that begins at the centre turns on a hub.
            if inner == 0 { blade.addEllipse(in: CGRect(x: -width, y: -width, width: width * 2, height: width * 2)) }
            needle.path = blade
            needle.position = geometry.center
        }
        track.strokeColor = NSColor(dial.palette.control).cgColor
        red.strokeColor = NSColor(dial.palette.error.opacity(0.45)).cgColor
        red.strokeStart = CGFloat(dial.redline ?? 1)
        red.isHidden = dial.redline == nil
        lit.strokeColor = NSColor(dial.tint).cgColor
        needle.fillColor = NSColor(dial.palette.ink).cgColor
        guard dial.level != level else { return }
        let moves = level != nil && !dial.still
        level = dial.level
        lit.isHidden = dial.level <= 0
        turn(lit, "strokeEnd", CGFloat(dial.level), moves)
        turn(needle, "transform.rotation.z", DialGeometry.angle(dial.level), moves)
    }

    private func turn(_ layer: CALayer, _ key: String, _ value: CGFloat, _ moves: Bool) {
        let from = layer.presentation()?.value(forKeyPath: key)
        layer.setValue(value, forKeyPath: key)
        guard moves else {
            layer.removeAnimation(forKey: key)
            return
        }
        let spring = CASpringAnimation(keyPath: key)
        spring.stiffness = 62
        spring.damping = 12
        spring.fromValue = from
        spring.duration = spring.settlingDuration
        layer.add(spring, forKey: key)
    }
}

/// One dial: an arc lit as far as its level and a needle standing at it.
/// The large one carries its marks, its reading and what it is of inside.
struct SpeedDial: View {
    let dial: SpeedDialModel
    let marks: [SpeedMarkModel]
    let large: Bool
    let palette: QuickPalette
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let level = min(max(dial.level, 0), 1)
        let geometry = large
            ? DialGeometry(size: CGSize(width: 126, height: 92), lineWidth: 6)
            : DialGeometry(size: CGSize(width: 38, height: 28), lineWidth: 3)
        ZStack(alignment: .topLeading) {
            DialFace(
                geometry: geometry,
                level: level,
                redline: marks.last?.level,
                needle: large ? (0.66, 1.05, 5) : (0, 0.8, 2.6),
                tint: large ? palette.accent : palette.client(dial.id),
                still: reduceMotion,
                palette: palette
            )
            .equatable()
            if large {
                ForEach(Array(marks.enumerated()), id: \.offset) { _, mark in
                    // The needle stands over the one it is at.
                    if abs(mark.level - level) >= 0.07 {
                        Text(mark.label)
                            .font(.panel(.xs).monospacedDigit())
                            .foregroundColor(palette.muted)
                            .fixedSize()
                            .position(geometry.point(mark.level, inside: 11))
                    }
                }
                VStack(spacing: 0) {
                    Text(dial.label)
                        .font(.panel(.xs))
                        .foregroundColor(palette.muted)
                    HStack(alignment: .firstTextBaseline, spacing: 1) {
                        // A word in place of a number keeps between the marks.
                        Text(dial.reading).font(.panel(.lg, .semibold).monospacedDigit())
                            .foregroundColor(palette.ink)
                            .lineLimit(1)
                            .minimumScaleFactor(0.7)
                            .frame(width: dial.unit.isEmpty ? 56 : nil)
                        Text(dial.unit).font(.panel(.xs)).foregroundColor(palette.muted)
                    }
                }
                .fixedSize()
                .position(x: geometry.center.x, y: geometry.size.height - 17)
            }
        }
        .frame(width: geometry.size.width, height: geometry.size.height)
    }
}

/// How fast the shown instance is spending: a line while it is not, and once
/// it is, every client together on the large dial and each on a small one.
struct SpeedCard: View, Equatable {
    let speed: SpeedCardModel
    let dials: Bool
    let palette: QuickPalette

    var body: some View {
        if dials {
            HStack(spacing: 6) {
                SpeedDial(dial: speed.total, marks: speed.marks, large: true, palette: palette)
                    .help(speed.total.exact)
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel(speed.total.label)
                    .accessibilityValue(speed.total.reading + speed.total.unit)
                HStack(spacing: 0) {
                    ForEach(speed.clients) { client in
                        VStack(spacing: 1) {
                            SpeedDial(dial: client, marks: [], large: false, palette: palette)
                            Text(client.label)
                                .font(.panel(.xs))
                                .foregroundColor(palette.muted)
                            Text(client.reading)
                                .font(.panel(.xs, .medium).monospacedDigit())
                                .foregroundColor(client.level > 0 ? palette.ink : palette.muted)
                        }
                        .lineLimit(1)
                        .minimumScaleFactor(0.85)
                        .frame(maxWidth: .infinity)
                        .help(client.exact)
                        .accessibilityElement(children: .ignore)
                        .accessibilityLabel(t("\(client.label) 速率"))
                        .accessibilityValue(client.reading + client.unit)
                    }
                }
            }
            .padding(.leading, 10)
            .padding(.trailing, 6)
            .padding(.vertical, 8)
            .grouped(palette)
        } else {
            HStack(spacing: 6) {
                Text(speed.total.label)
                Text(speed.total.reading + speed.total.unit).monospacedDigit()
                Spacer(minLength: 0)
            }
            .font(.panel(.xs))
            .foregroundColor(palette.muted)
            .frame(height: 16)
            .help(speed.total.exact)
            .accessibilityElement(children: .combine)
        }
    }
}

// MARK: - Gateway

/// Whether the gateway shown runs, how it picks a provider, and its switch.
struct GatewayBar: View, Equatable {
    let store: QuickPanelStore
    let gateway: GatewayCardModel
    let busy: Bool
    let palette: QuickPalette

    static func == (a: Self, b: Self) -> Bool {
        a.gateway.running == b.gateway.running && a.gateway.statusLabel == b.gateway.statusLabel
            && a.gateway.mode == b.gateway.mode && a.gateway.waitingBadge == b.gateway.waitingBadge
            && a.gateway.powerBlocked == b.gateway.powerBlocked
            && a.busy == b.busy && a.palette == b.palette
    }

    private struct Mode: Identifiable, Equatable {
        let id: String
        let label: String
    }

    var body: some View {
        HStack(spacing: 10) {
            HStack(spacing: 8) {
                Text(gateway.statusLabel)
                    .font(.panel(.md, .semibold))
                    .foregroundColor(gateway.running ? palette.success : palette.ink)
                if let waiting = gateway.waitingBadge {
                    Text(waiting)
                        .font(.panel(.sm, .medium).monospacedDigit())
                        .foregroundColor(palette.warning)
                }
            }
            Spacer(minLength: 4)
            PanelSegments(
                choices: [Mode(id: "manual", label: t("手动")), Mode(id: "auto", label: t("自动"))],
                chosen: gateway.mode,
                padding: 10,
                palette: palette,
                choose: { if $0 != gateway.mode { store.act("toggleGatewayMode") } }
            ) { mode in
                Text(mode.label)
                    .font(.panel(.sm, mode.id == gateway.mode ? .medium : .regular))
                    .foregroundColor(mode.id == gateway.mode ? palette.ink : palette.muted)
            }
            .frame(height: 24)
            .disabled(busy)
            .opacity(busy ? 0.6 : 1)
            .accessibilityElement(children: .contain)
            .accessibilityLabel(t("路由模式"))
            Toggle(
                "",
                isOn: Binding(get: { gateway.running }, set: { _ in store.act("toggleGatewayPower") })
            )
            .toggleStyle(PanelSwitch(palette: palette))
            .disabled(busy || gateway.powerBlocked != nil)
            .accessibilityLabel(gateway.powerLabel)
            .help(gateway.powerBlocked ?? gateway.powerLabel)
        }
        .frame(height: 28)
    }
}

/// The requests that have waited a minute, two of them until asked for all.
struct LongWaits: View, Equatable {
    let store: QuickPanelStore
    let waits: [LongWaitModel]
    let all: Bool
    let palette: QuickPalette

    static func == (a: Self, b: Self) -> Bool {
        a.waits == b.waits && a.all == b.all && a.palette == b.palette
    }

    var body: some View {
        VStack(spacing: 0) {
            ForEach(all ? waits : Array(waits.prefix(2))) { wait in
                if wait.id != waits.first?.id { hairline }
                row(wait)
            }
            if waits.count > 2 {
                hairline
                Button(action: {
                    store.waitsOpen.toggle()
                    store.askRefit()
                }) {
                    Text(all ? t("收起") : t("其余 \(waits.count - 2) 个请求"))
                        .font(.panel(.sm))
                        .foregroundColor(palette.accent)
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(PanelButton(palette: palette, height: 28))
            }
        }
        .grouped(palette)
    }

    private var hairline: some View {
        Rectangle().fill(palette.line).frame(height: 0.5).padding(.leading, 10)
    }

    private func row(_ wait: LongWaitModel) -> some View {
        HStack(alignment: .center, spacing: 10) {
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    Text(wait.providerName)
                        .font(.panel(.md, .medium))
                        .foregroundColor(palette.ink)
                        .layoutPriority(1)
                    Text(wait.model).foregroundColor(palette.muted)
                    Spacer(minLength: 0)
                    Text(wait.startedAtText).foregroundColor(palette.muted).fixedSize()
                }
                Text("\(wait.phaseText) · \(wait.timingText)")
                    .foregroundColor(palette.muted)
                    .lineLimit(2)
                    .fixedSize(horizontal: false, vertical: true)
                if let received = wait.receivedText, let rate = wait.rateText {
                    Text("\(received) · \(rate)").foregroundColor(palette.muted)
                }
            }
            .font(.panel(.sm).monospacedDigit())
            .lineLimit(1)
            Button(action: { store.act("cancelWait", ["requestId": wait.requestId]) }) {
                Text(wait.cancelling ? t("重发中…") : t("重发"))
                    .font(.panel(.sm, .medium))
                    .foregroundColor(palette.ink)
            }
            .buttonStyle(PanelButton(palette: palette, kind: .filled))
            .disabled(wait.cancelling)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
    }
}

// MARK: - Providers

struct ProviderRow: View, Equatable {
    let store: QuickPanelStore
    let provider: ProviderCardModel
    let auto: Bool
    let open: Bool
    let busy: Bool
    let lifted: Bool
    let palette: QuickPalette
    @State private var hovering = false

    static func == (a: Self, b: Self) -> Bool {
        a.provider == b.provider && a.auto == b.auto && a.open == b.open
            && a.busy == b.busy && a.lifted == b.lifted && a.palette == b.palette
    }

    /// In automatic mode a provider is put to use by being queued, and one
    /// that takes no ordinary request is in either mode. In manual mode one
    /// of the others is chosen.
    private var byQueue: Bool { auto || provider.specialOnly }
    private var inUse: Bool { byQueue ? provider.queued : provider.selected }
    private var chosen: Bool { !auto && provider.selected }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 6) {
                handle
                place
                Text(provider.name)
                    .font(.panel(.md, .medium))
                    .foregroundColor(palette.ink)
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .help(provider.name)
                if !provider.quotaOff { quota }
                use
                Button(action: { store.toggle(provider) }) {
                    Image(systemName: "chevron.right")
                        .font(.system(size: 10, weight: .semibold))
                        .foregroundColor(palette.muted)
                        .rotationEffect(.degrees(open ? 90 : 0))
                }
                .buttonStyle(PanelButton(palette: palette, width: 20))
                .accessibilityLabel(open ? t("收起 \(provider.name) 的设置") : t("展开 \(provider.name) 的设置"))
                .help(open ? t("收起") : t("展开接收范围、上限、编辑与测试"))
            }
            .frame(height: 24)
            if provider.specialOnly || provider.handoffStatus != nil || provider.runtimeAlert != nil {
                says.padding(.leading, 50).padding(.top, 2)
            }
            if open {
                settings.padding(.leading, 50).padding(.top, 6)
            }
        }
        .padding(.leading, 6)
        .padding(.trailing, 6)
        .padding(.vertical, 7)
        .background(ground)
        .onHover { hovering = $0 }
        .overlay(
            QuickPopupMenuOverlay(
                isEnabled: !busy,
                opens: .right,
                accessibilityTitle: provider.name,
                items: menu
            )
        )
    }

    @ViewBuilder
    private var ground: some View {
        if lifted {
            RoundedRectangle(cornerRadius: Metric.small, style: .continuous)
                .fill(palette.raised)
                .shadow(color: .black.opacity(0.22), radius: 6, y: 2)
        } else if chosen {
            palette.accentSoft
        } else if hovering {
            palette.hover.opacity(0.6)
        }
    }

    private var handle: some View {
        Image(systemName: "line.3.horizontal")
            .font(.panel(.xs))
            .foregroundColor(palette.muted.opacity(hovering || lifted ? 0.9 : 0.45))
            .frame(width: 14, height: 24)
            .contentShape(Rectangle())
            .gesture(
                DragGesture(minimumDistance: 4, coordinateSpace: .named("providers"))
                    .onChanged { store.dragged(provider.id, by: $0.translation.height) }
                    .onEnded { _ in store.drop() }
            )
            .accessibilityLabel(t("排序 \(provider.name)"))
            .accessibilityAction(named: t("上移")) { store.move(provider.id, by: -1) }
            .accessibilityAction(named: t("下移")) { store.move(provider.id, by: 1) }
            .help(t("拖动排序，右键可上移或下移"))
    }

    /// Its turn in the queue, or the mark of the one chosen.
    @ViewBuilder
    private var place: some View {
        Group {
            if auto {
                let last = provider.lastSuccessful
                Text(provider.priority ?? "")
                    .font(.panel(.xs, .semibold).monospacedDigit())
                    .foregroundColor(last ? palette.accent : palette.muted)
                    .fixedSize()
                    .padding(.horizontal, 3)
                    .padding(.vertical, 1)
                    .background(RoundedRectangle(cornerRadius: 4).fill(last ? palette.accentSoft : .clear))
                    .help(last ? t("最近成功") : "")
            } else if provider.selected {
                Image(systemName: "checkmark")
                    .font(.panel(.xs, .bold))
                    .foregroundColor(palette.accent)
            } else {
                Color.clear
            }
        }
        .frame(width: 24)
    }

    private var quota: some View {
        HStack(spacing: 0) {
            Button(action: { store.showDetail(provider.id) }) {
                Text(provider.quota.compactValue)
                    .font(.panel(.sm, .medium).monospacedDigit())
                    .foregroundColor(palette.quota(provider.quota.tone))
            }
            .buttonStyle(PanelButton(palette: palette, padding: 5))
            .accessibilityLabel(t("\(provider.name) 额度 \(provider.quota.compactValue)"))
            .help([provider.quota.subscriptionLabel, provider.quota.headline].compactMap { $0 }.joined(separator: " · "))
            RefreshQuota(store: store, provider: provider, palette: palette)
        }
        .fixedSize()
    }

    /// The queue switch, or the choice of the one provider.
    private var use: some View {
        Button(action: putToUse) {
            ZStack {
                // As wide as any row's, so that they stand in a column.
                ForEach([t("已入队"), t("未入队"), t("已选择"), t("选择")], id: \.self) { Text($0).hidden() }
                Text(byQueue ? provider.queueLabel : provider.selectLabel)
            }
            .font(.panel(.sm, .medium))
            .foregroundColor(inUse ? palette.accent : palette.ink)
            .frame(minWidth: 42)
            .fixedSize()
        }
        .buttonStyle(PanelButton(palette: palette, kind: inUse ? .tinted : .filled, padding: 5))
        .disabled(busy)
        .accessibilityLabel("\(provider.name) \(byQueue ? provider.queueLabel : provider.selectLabel)")
        .help(byQueue ? queueing : t("手动模式只使用所选供应商"))
    }

    private var queueing: String { provider.queued ? t("移出队列") : t("加入队列") }

    private func putToUse() {
        store.act(byQueue ? "toggleProviderQueue" : "selectProvider", ["id": provider.id])
    }

    /// What there is to say of it now: nothing, as a rule.
    private var says: some View {
        HStack(spacing: 8) {
            if provider.specialOnly {
                Text(t("仅特殊请求")).foregroundColor(palette.muted).fixedSize()
            }
            if let handoff = provider.handoffStatus {
                Text(handoff).foregroundColor(palette.accent).fixedSize()
            }
            if let alert = provider.runtimeAlert {
                Button(action: {
                    var more: [String: Any] = ["clientId": store.clientId, "providerId": provider.id]
                    if let event = provider.faultEventId { more["eventId"] = event }
                    store.openMain("logs", more)
                }) {
                    HStack(spacing: 3) {
                        Text(alert)
                            .lineLimit(2)
                            .multilineTextAlignment(.leading)
                            .fixedSize(horizontal: false, vertical: true)
                        Image(systemName: "chevron.right").font(.system(size: 8, weight: .bold))
                    }
                    .foregroundColor(palette.warning)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help(t("\(alert)（点击查看日志）"))
                if provider.canReset == true {
                    Button(t("重置")) { store.act("resetProvider", ["id": provider.id]) }
                        .buttonStyle(.plain)
                        .foregroundColor(palette.accent)
                        .disabled(busy)
                        .accessibilityLabel(t("\(provider.name) 重置熔断"))
                        .help(t("重置熔断"))
                        .fixedSize()
                }
            }
            Spacer(minLength: 0)
        }
        .font(.panel(.xs, .medium).monospacedDigit())
        .lineLimit(1)
        .frame(minHeight: 16)
    }

    /// The limits beside the policies, or on a line of their own where the
    /// words of the language shown leave them no room there.
    private var settings: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 4) {
                if provider.showCodexPolicies {
                    policy(t("压缩后"), provider.handoffAfterCompaction, "handoffAfterCompaction")
                }
                if provider.showNewThreads {
                    policy(t("新线程"), provider.takeNewThreads, "takeNewThreads")
                }
                if limitsBeside { limits }
                Spacer(minLength: 0)
                icon(t("编辑 API"), action: "edit") {
                    Image(systemName: "square.and.pencil").font(.panel(.sm)).foregroundColor(palette.muted)
                }
                icon(t("连接测试"), action: "testing") {
                    ConnectionTestPulseIcon(color: palette.muted)
                }
            }
            if !limitsBeside { HStack(spacing: 4) { limits } }
        }
        .fixedSize(horizontal: false, vertical: true)
        .disabled(busy)
    }

    private var limitsBeside: Bool {
        guard provider.showCodexPolicies, provider.showNewThreads else { return true }
        let words = [t("压缩后"), t("新线程"), provider.concurrencyLabel, provider.rpmLabel].joined()
        let font = NSFont.systemFont(ofSize: PanelType.xs.rawValue, weight: .medium)
        let marked = provider.handoffAfterCompaction || provider.takeNewThreads
        // The padding of the four (56), what is between them (20), the two
        // icons (48) and a mark (24). Added up here, as an older compiler
        // takes too long over the sum.
        let around: CGFloat = marked ? 148 : 124
        let width = (words as NSString).size(withAttributes: [.font: font]).width
        return width + around <= 354
    }

    @ViewBuilder
    private var limits: some View {
        limit(provider.concurrencyLabel, "concurrency", provider.maxConcurrency > 0)
        limit(provider.rpmLabel, "rpm", provider.maxRpm > 0)
    }

    private func policy(_ label: String, _ on: Bool, _ field: String) -> some View {
        Button(action: { store.act("toggleProviderPolicy", ["id": provider.id, "field": field]) }) {
            HStack(spacing: 3) {
                if on { Image(systemName: "checkmark").font(.system(size: 9, weight: .bold)) }
                Text(label)
            }
            .font(.panel(.xs, .medium))
            .foregroundColor(on ? palette.accent : palette.muted)
        }
        .buttonStyle(PanelButton(palette: palette, kind: on ? .tinted : .filled, padding: 7))
        .accessibilityAddTraits(on ? .isSelected : [])
        .fixedSize()
    }

    private func limit(_ label: String, _ kind: String, _ set: Bool) -> some View {
        Button(action: { store.openLimit(provider, kind) }) {
            Text(label)
                .font(.panel(.xs, .medium).monospacedDigit())
                .foregroundColor(set ? palette.ink : palette.muted)
                .minimumScaleFactor(0.8)
        }
        .buttonStyle(PanelButton(palette: palette, kind: .filled, padding: 7))
    }

    private func icon<Icon: View>(_ label: String, action: String, @ViewBuilder icon: () -> Icon) -> some View {
        Button(action: { openInMain(action) }, label: icon)
            .buttonStyle(PanelButton(palette: palette, width: 24))
            .accessibilityLabel("\(provider.name) \(label)")
            .help(label)
    }

    private func openInMain(_ action: String) {
        store.openMain("gateway", [
            "clientId": store.clientId, "providerId": provider.id, "providerAction": action,
        ])
    }

    /// The panel a web view draws (`QuickProvider.tsx`) has the same menu.
    private func menu() -> [QuickPopupItemSpec] {
        var items: [QuickPopupItemSpec] = [useItem]
        if auto && !provider.specialOnly {
            items.append(QuickPopupItemSpec(title: t("只用这家（切到手动）")) {
                store.act("selectProvider", ["id": provider.id])
            })
        }
        items.append(.separator)
        items += moveItems()
        items.append(.separator)
        items += trialItems()
        items.append(.separator)
        items += settingItems()
        items.append(.separator)
        items += lookItems()
        return items
    }

    private var useItem: QuickPopupItemSpec {
        QuickPopupItemSpec(
            title: byQueue ? queueing : provider.selectLabel,
            enabled: byQueue || !provider.selected,
            action: putToUse
        )
    }

    private func moveItems() -> [QuickPopupItemSpec] {
        [
            QuickPopupItemSpec(title: t("移到最前"), enabled: provider.canMoveUp) { store.moveToFront(provider.id) },
            QuickPopupItemSpec(title: t("上移"), enabled: provider.canMoveUp) { store.move(provider.id, by: -1) },
            QuickPopupItemSpec(title: t("下移"), enabled: provider.canMoveDown) { store.move(provider.id, by: 1) },
        ]
    }

    private func trialItems() -> [QuickPopupItemSpec] {
        var items: [QuickPopupItemSpec] = [
            QuickPopupItemSpec(title: t("连接测试")) { openInMain("testing") }
        ]
        if provider.canReset == true {
            items.append(QuickPopupItemSpec(title: t("重置熔断")) {
                store.act("resetProvider", ["id": provider.id])
            })
        }
        return items
    }

    private func settingItems() -> [QuickPopupItemSpec] {
        [
            QuickPopupItemSpec(title: t("编辑 API")) { openInMain("edit") },
            QuickPopupItemSpec(title: t("并发上限")) { store.openLimit(provider, "concurrency") },
            QuickPopupItemSpec(title: t("RPM 上限")) { store.openLimit(provider, "rpm") },
        ]
    }

    private func lookItems() -> [QuickPopupItemSpec] {
        var items: [QuickPopupItemSpec] = []
        if !provider.quotaOff {
            items.append(QuickPopupItemSpec(title: t("查看额度")) { store.showDetail(provider.id) })
        }
        items.append(QuickPopupItemSpec(title: t("查看日志")) {
            store.openMain("logs", ["clientId": store.clientId, "providerId": provider.id])
        })
        return items
    }
}

private struct RefreshQuota: View {
    let store: QuickPanelStore
    let provider: ProviderCardModel
    let palette: QuickPalette

    var body: some View {
        Button(action: { store.act("refreshQuota", ["id": provider.id]) }) {
            if provider.quota.loading {
                ProgressView().controlSize(.mini)
            } else {
                Image(systemName: "arrow.clockwise")
                    .font(.panel(.xs, .medium))
                    .foregroundColor(provider.quota.hasError ? palette.error : palette.muted)
            }
        }
        .buttonStyle(PanelButton(palette: palette, width: 20))
        .disabled(provider.quota.refreshDisabled)
        .accessibilityLabel(t("刷新 \(provider.name) 额度"))
        .help(provider.quota.refreshTitle)
    }
}

struct ProviderList: View {
    @ObservedObject var store: QuickPanelStore
    let palette: QuickPalette
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let providers = store.providers
        let auto = store.model.gateway?.mode == "auto"
        VStack(spacing: 0) {
            ForEach(providers) { provider in
                let lifted = store.drag?.id == provider.id
                ProviderRow(
                    store: store,
                    provider: provider,
                    auto: auto,
                    open: store.isOpen(provider),
                    busy: store.model.busy || (store.drag != nil && !lifted),
                    lifted: lifted,
                    palette: palette
                )
                .equatable()
                .overlay(
                    Rectangle()
                        .fill(provider.id == providers.first?.id || store.drag != nil ? .clear : palette.line)
                        .frame(height: 0.5)
                        .padding(.leading, 50),
                    alignment: .top
                )
                .measured(provider.id, ProviderRowHeights.self)
                .offset(y: store.shift(of: provider.id))
                .animation(
                    lifted || reduceMotion || store.drag == nil
                        ? nil : .interactiveSpring(response: 0.26, dampingFraction: 0.86),
                    value: store.shift(of: provider.id)
                )
                .zIndex(lifted ? 1 : 0)
            }
        }
        .coordinateSpace(name: "providers")
        .onPreferenceChange(ProviderRowHeights.self) { store.rowHeights = $0 }
        .clipShape(RoundedRectangle(cornerRadius: Metric.medium, style: .continuous))
        .grouped(palette)
    }
}

/// What stands where there is nothing to list, and the one thing to do next.
struct EmptyNote: View {
    let title: String
    var detail: String?
    var busy = false
    var button: String?
    /// It has the panel to itself, and takes what is left of it.
    let alone: Bool
    let palette: QuickPalette
    var action: () -> Void = {}

    var body: some View {
        if alone {
            said.measured(PanelPart.middle, PanelPartHeights.self)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .grouped(palette)
        } else {
            said.frame(maxWidth: .infinity).grouped(palette)
        }
    }

    private var said: some View {
        VStack(spacing: 6) {
            if busy { ProgressView().controlSize(.small) }
            Text(title)
                .font(.panel(.md, .medium))
                .foregroundColor(busy ? palette.muted : palette.ink)
            if let detail = detail {
                Text(detail)
                    .font(.panel(.sm))
                    .foregroundColor(palette.muted)
                    .multilineTextAlignment(.center)
                    .lineLimit(4)
                    .fixedSize(horizontal: false, vertical: true)
                    .help(detail)
            }
            if let button = button {
                Button(action: action) {
                    Text(button).font(.panel(.sm, .medium)).foregroundColor(palette.onAccent)
                }
                .buttonStyle(PanelButton(palette: palette, kind: .primary, height: 28, padding: 14))
                .padding(.top, 6)
            }
        }
        .padding(.horizontal, 24)
        .padding(.vertical, 22)
    }
}

// MARK: - Foot of the panel

struct PanelFooter: View, Equatable {
    let store: QuickPanelStore
    /// What is this machine's alone; none for a server.
    let controls: ControlsCardModel?
    let switching: Bool
    let palette: QuickPalette

    static func == (a: Self, b: Self) -> Bool {
        a.controls == b.controls && a.switching == b.switching && a.palette == b.palette
    }

    var body: some View {
        HStack(spacing: 2) {
            Button(action: { store.dispatch("openMain") }) {
                HStack(spacing: 3) {
                    Text(t("打开 Vela"))
                    Image(systemName: "arrow.up.right").font(.system(size: 9, weight: .semibold))
                }
            }
            .buttonStyle(PanelButton(palette: palette, padding: 6))
            .fixedSize()
            Button(t("管理供应商")) {
                store.openMain("gateway", store.clientId.isEmpty ? [:] : ["clientId": store.clientId])
            }
            .buttonStyle(PanelButton(palette: palette, padding: 6))
            .fixedSize()
            Spacer(minLength: 4)
            if let controls = controls {
                if controls.showClamshell { clamshell(controls) }
                quit(controls)
            }
        }
        .font(.panel(.sm))
        .foregroundColor(palette.muted)
        .padding(.horizontal, 8)
        .frame(height: 36)
        .overlay(Rectangle().fill(palette.line).frame(height: 0.5), alignment: .top)
    }

    private func clamshell(_ controls: ControlsCardModel) -> some View {
        HStack(spacing: 6) {
            Text(t("合盖不休眠"))
                .lineLimit(1)
                .minimumScaleFactor(0.85)
                .accessibilityHidden(true)
            if controls.clamshellReadError != nil {
                Image(systemName: "exclamationmark.triangle.fill")
                    .font(.panel(.xs))
                    .foregroundColor(palette.warning)
            }
            Toggle(
                "",
                isOn: Binding(
                    get: { controls.clamshellEnabled },
                    set: { _ in store.dispatch("toggleClamshell") }
                )
            )
            .toggleStyle(PanelSwitch(palette: palette, height: 16))
            .disabled(controls.clamshellDisabled || switching)
            .accessibilityLabel(t("合盖不休眠"))
        }
        .padding(.trailing, 4)
        .help(controls.clamshellReadError ?? t("用电池时合上盖子也不休眠"))
    }

    private func quit(_ controls: ControlsCardModel) -> some View {
        let clients = [("codex", "ChatGPT / Codex"), ("claude", "Claude Code")]
        let quitting = clients.first(where: { $0.0 == controls.quitBusy })?.1
        return Group {
            if let quitting = quitting {
                ProgressView().controlSize(.mini).help(t("正在退出 \(quitting)…"))
            } else {
                Image(systemName: "ellipsis").font(.panel(.sm, .semibold))
            }
        }
        .frame(width: 28, height: 24)
        .background(RoundedRectangle(cornerRadius: Metric.small, style: .continuous).fill(palette.control))
        .opacity(switching ? 0.45 : 1)
        .accessibilityHidden(true)
        .overlay(
            QuickPopupMenuOverlay(
                isEnabled: quitting == nil && !switching,
                opens: .left,
                accessibilityTitle: t("退出客户端"),
                items: {
                    clients.map { target, name in
                        QuickPopupItemSpec(title: t("退出 \(name)")) {
                            store.dispatch("forceQuit", ["target": target])
                        }
                    }
                }
            )
        )
    }
}

/// What is said for a while, over the panel's foot and in nobody's way.
struct PanelToasts: View {
    @ObservedObject var store: QuickPanelStore
    let palette: QuickPalette
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private struct Toast: Identifiable, Equatable {
        let id: String
        let text: String
        let wrong: Bool
        /// None for what stands until it is right again.
        let dismiss: String?
    }

    private var toasts: [Toast] {
        let model = store.model
        let texts: [(String, String?, Bool, String?)] = [
            ("decode", store.decodeFailed ? t("面板数据格式不符，显示的是上一次的内容") : nil, true, nil),
            ("power", model.remote ? nil : model.controls.powerError, true, "dismissPowerError"),
            ("error", model.errorBanner, true, "dismissError"),
            ("notice", model.noticeBanner, false, "dismissNotice"),
        ]
        return texts.compactMap { id, text, wrong, dismiss in
            guard let text = text, !text.isEmpty else { return nil }
            return Toast(id: id, text: text, wrong: wrong, dismiss: dismiss)
        }
    }

    var body: some View {
        VStack(spacing: 6) {
            ForEach(toasts) { toast in
                HStack(alignment: .firstTextBaseline, spacing: 7) {
                    Image(systemName: toast.wrong ? "exclamationmark.triangle.fill" : "checkmark.circle.fill")
                        .foregroundColor(toast.wrong ? palette.error : palette.success)
                        .accessibilityHidden(true)
                    Text(toast.text)
                        .foregroundColor(palette.ink)
                        .lineLimit(4)
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .help(toast.text)
                    if let dismiss = toast.dismiss {
                        Button(action: { store.dispatch(dismiss) }) {
                            Image(systemName: "xmark")
                                .font(.system(size: 9, weight: .bold))
                                .foregroundColor(palette.muted)
                        }
                        .buttonStyle(PanelButton(palette: palette, height: 20, width: 20))
                        .accessibilityLabel(t("关闭提示"))
                    }
                }
                .font(.panel(.sm))
                .padding(.leading, 10)
                .padding(.trailing, 6)
                .padding(.vertical, 6)
                .background(
                    RoundedRectangle(cornerRadius: Metric.medium, style: .continuous)
                        .fill(palette.raised)
                        .shadow(color: .black.opacity(0.18), radius: 8, y: 3)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: Metric.medium, style: .continuous)
                        .strokeBorder(palette.line, lineWidth: 0.5)
                )
                .accessibilityElement(children: .contain)
                .transition(reduceMotion ? .opacity : .move(edge: .bottom).combined(with: .opacity))
            }
        }
        .padding(.horizontal, Metric.inset)
        .padding(.bottom, 8)
        .animation(.easeOut(duration: 0.18), value: toasts)
    }
}

// MARK: - Sheets

/// A card over the dimmed panel; a click beside it closes it.
private struct Sheet<Content: View>: View {
    let palette: QuickPalette
    let width: CGFloat
    let close: () -> Void
    @ViewBuilder let content: Content

    var body: some View {
        ZStack {
            Color.black.opacity(palette.isDark ? 0.36 : 0.16)
                .contentShape(Rectangle())
                .onTapGesture(perform: close)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 10) { content }
                .padding(14)
                .frame(width: width)
                .background(
                    RoundedRectangle(cornerRadius: Metric.large, style: .continuous)
                        .fill(palette.raised)
                        .shadow(color: .black.opacity(0.24), radius: 14, y: 6)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: Metric.large, style: .continuous)
                        .strokeBorder(palette.line, lineWidth: 0.5)
                )
                .accessibilityElement(children: .contain)
                .accessibilityAddTraits(.isModal)
        }
    }
}

/// How many requests a provider is given at once, or in a minute.
struct LimitSheet: View {
    @ObservedObject var store: QuickPanelStore
    let draft: LimitDraft
    let palette: QuickPalette
    @State private var value: String
    @FocusState private var focused: Bool

    init(store: QuickPanelStore, draft: LimitDraft, palette: QuickPalette) {
        self.store = store
        self.draft = draft
        self.palette = palette
        _value = State(initialValue: draft.value)
    }

    var body: some View {
        Sheet(palette: palette, width: 264, close: store.closeLimit) {
            Text(draft.kind == "rpm" ? t("\(draft.providerName) · RPM 上限") : t("\(draft.providerName) · 并发上限"))
                .font(.panel(.md, .semibold))
                .foregroundColor(palette.ink)
                .lineLimit(1)
                .truncationMode(.middle)
            VStack(alignment: .leading, spacing: 5) {
                Text(t("上限（0 不限）")).font(.panel(.sm)).foregroundColor(palette.muted)
                TextField("0", text: $value, onCommit: submit)
                    .focused($focused)
                    .textFieldStyle(.plain)
                    .font(.panel(.md).monospacedDigit())
                    .foregroundColor(palette.ink)
                    .padding(.horizontal, 8)
                    .frame(height: 28)
                    .background(RoundedRectangle(cornerRadius: Metric.small, style: .continuous).fill(palette.field))
                    .overlay(
                        RoundedRectangle(cornerRadius: Metric.small, style: .continuous)
                            .strokeBorder(focused ? palette.accent : palette.lineStrong, lineWidth: focused ? 1.5 : 0.5)
                    )
                    .accessibilityLabel(t("上限（0 不限）"))
                    .onAppear { DispatchQueue.main.async { focused = true } }
            }
            if let error = store.model.limitError, !error.isEmpty {
                Text(error)
                    .font(.panel(.sm))
                    .foregroundColor(palette.error)
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack(spacing: 8) {
                Spacer(minLength: 0)
                Button(action: store.closeLimit) {
                    Text(t("取消")).font(.panel(.sm, .medium)).foregroundColor(palette.ink)
                }
                .buttonStyle(PanelButton(palette: palette, kind: .filled, height: 28, padding: 14))
                Button(action: submit) {
                    Text(store.model.busy ? t("保存中…") : t("保存"))
                        .font(.panel(.sm, .medium))
                        .foregroundColor(palette.onAccent)
                }
                .buttonStyle(PanelButton(palette: palette, kind: .primary, height: 28, padding: 14))
                .disabled(store.model.busy)
            }
        }
    }

    private func submit() {
        guard let draft = store.limit, !store.model.busy else { return }
        var payload: [String: Any] = [
            "instanceId": draft.instanceId,
            "clientId": draft.clientId,
            "id": draft.providerId,
            "kind": draft.kind,
            "value": value,
        ]
        if let revision = draft.expectedRevision { payload["expectedRevision"] = revision }
        store.dispatch("saveProviderLimit", payload)
    }
}

/// All there is to say of one provider's quota.
struct QuotaSheet: View {
    @ObservedObject var store: QuickPanelStore
    let provider: ProviderCardModel
    let palette: QuickPalette
    @State private var contentHeight: CGFloat = 0
    /// The sheet's own head and padding, and the panel seen around it.
    private static let around: CGFloat = 62 + 48

    private var detail: QuotaDetailModel { provider.quota.detail }

    var body: some View {
        GeometryReader { panel in
            Sheet(palette: palette, width: 388, close: { store.showDetail(nil) }) {
                HStack(spacing: 8) {
                    Text(t("\(provider.name) 额度"))
                        .font(.panel(.md, .semibold))
                        .foregroundColor(palette.ink)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Spacer(minLength: 4)
                    Button(action: { store.showDetail(nil) }) {
                        Image(systemName: "xmark").font(.panel(.sm, .medium)).foregroundColor(palette.muted)
                    }
                    .buttonStyle(PanelButton(palette: palette, width: 24))
                    .accessibilityLabel(t("关闭额度详情"))
                }
                ScrollView(.vertical) {
                    content.background(
                        GeometryReader { geo in
                            Color.clear
                                .onAppear { contentHeight = geo.size.height }
                                .onChange(of: geo.size.height) { contentHeight = $0 }
                        }
                    )
                }
                // As high as what it holds, and never past the panel.
                .frame(height: min(max(contentHeight, 40), max(120, panel.size.height - Self.around)))
            }
            .preference(key: PanelPartHeights.self, value: [.sheet: contentHeight + Self.around])
        }
    }

    private var content: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let banner = detail.keyOnlyBanner { note(banner) }
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(detail.headline)
                    .font(.panel(.lg, .semibold).monospacedDigit())
                    .foregroundColor(palette.quota(provider.quota.tone))
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 4)
                if let source = detail.sourceLabel { note(source) }
                if let updated = detail.updatedTime {
                    note(updated).help(detail.updatedTitle ?? "")
                }
                RefreshQuota(store: store, provider: provider, palette: palette)
            }
            if let warning = detail.keyWarning { note(warning, palette.warning) }
            if let error = detail.errorText { note(error, palette.error) }
            ForEach(detail.subscriptions) { subscription in
                VStack(alignment: .leading, spacing: 6) {
                    HStack(spacing: 6) {
                        Text(subscription.title).font(.panel(.sm, .semibold)).foregroundColor(palette.ink)
                        if let badge = subscription.statusBadge { note(badge, palette.warning) }
                        Spacer(minLength: 4)
                        if let expires = subscription.expiresText { note(expires) }
                    }
                    plans(t("周期"), unit: subscription.unitBadge, subscription.plans)
                }
                .padding(10)
                .background(ground)
            }
            if !detail.standalonePlans.isEmpty {
                plans(t("额度"), unit: detail.standaloneUnit, detail.standalonePlans)
                    .padding(10)
                    .background(ground)
            }
            if let expiry = detail.expiryText { note(expiry) }
            if !detail.usageRows.isEmpty { usage }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var ground: some View {
        RoundedRectangle(cornerRadius: Metric.small, style: .continuous).fill(palette.control.opacity(0.7))
    }

    private func note(_ text: String, _ color: Color? = nil) -> some View {
        Text(text)
            .font(.panel(.xs).monospacedDigit())
            .foregroundColor(color ?? palette.muted)
            .fixedSize(horizontal: false, vertical: true)
    }

    private var usage: some View {
        VStack(alignment: .leading, spacing: 6) {
            Button(action: {
                store.usageOpen.toggle()
                store.askRefit()
            }) {
                HStack(spacing: 5) {
                    Image(systemName: "chevron.right")
                        .font(.system(size: 9, weight: .semibold))
                        .rotationEffect(.degrees(store.usageOpen ? 90 : 0))
                    Text(t("用量统计")).font(.panel(.sm, .medium))
                }
                .foregroundColor(palette.muted)
            }
            .buttonStyle(PanelButton(palette: palette, padding: 6))
            .padding(.leading, -6)
            if store.usageOpen {
                VStack(spacing: 5) {
                    cells(t("时间"), t("请求"), "Token", t("费用")).foregroundColor(palette.muted)
                    ForEach(detail.usageRows) { row in
                        cells(row.label, row.requests, row.tokens, row.cost).foregroundColor(palette.ink)
                    }
                }
                .padding(10)
                .background(ground)
            }
        }
    }

    private func cells(_ first: String, _ rest: String...) -> some View {
        HStack {
            Text(first)
                .minimumScaleFactor(0.8)
                .foregroundColor(palette.muted)
                .frame(width: 44, alignment: .leading)
            ForEach(Array(rest.enumerated()), id: \.offset) { _, text in
                Text(text).frame(maxWidth: .infinity, alignment: .trailing)
            }
        }
        .font(.panel(.xs).monospacedDigit())
        .lineLimit(1)
    }

    private func plans(_ label: String, unit: String?, _ rows: [QuotaPlanRowModel]) -> some View {
        VStack(spacing: 6) {
            planLine(
                Text(unit.map { t("\(label)（\($0)）") } ?? label),
                Text(t("剩余")),
                Text(t("已用 / 上限"))
            )
            .font(.panel(.xs))
            .foregroundColor(palette.muted)
            ForEach(rows) { row in
                VStack(alignment: .leading, spacing: 1) {
                    planLine(
                        Text(row.name).foregroundColor(palette.ink),
                        Text(row.remainingText).fontWeight(.medium).foregroundColor(palette.ink),
                        Text("\(row.usedText) / \(row.totalText)").foregroundColor(palette.muted)
                    )
                    .font(.panel(.sm).monospacedDigit())
                    if let reset = row.resetText { note(reset).help(row.resetTitle ?? reset) }
                }
            }
        }
    }

    private func planLine(_ name: Text, _ left: Text, _ used: Text) -> some View {
        HStack(alignment: .firstTextBaseline) {
            name.frame(maxWidth: .infinity, alignment: .leading)
            left.frame(width: 84, alignment: .trailing)
            used.frame(width: 124, alignment: .trailing)
        }
        .lineLimit(1)
        .minimumScaleFactor(0.85)
    }
}

// MARK: - Freeze overlay

/// One corner of ice, pre-parsed once in a 180-unit box and scaled on demand.
private struct IceGlyph: Shape {
    let unitPath: Path

    static let deep = IceGlyph(unitPath: parse("M0 0H176L142 11 151 28 118 24 123 49 92 38 97 71 69 60 73 96 47 85 50 126 24 110 28 149 10 136 0 176Z"))
    static let facet = IceGlyph(unitPath: parse("M0 0H156L121 9 131 23 99 20 104 42 76 31 82 61 58 51 61 83 39 73 41 111 19 96 23 132 8 120 0 156Z"))
    static let inner = IceGlyph(unitPath: parse("M0 0H112L74 12 92 27 54 23 65 48 38 36 47 66 24 55 30 90 12 74 0 112Z"))
    static let vein = IceGlyph(unitPath: parse("M2 2 92 90M18 18 58 16 78 8M34 34 78 32 106 19M50 50 86 55 114 47M68 68 98 73 121 66M18 18 16 58 8 82M34 34 31 79 18 105M50 50 54 88 46 115M68 68 72 99 65 123M0 10 24 10 42 0M10 0 10 24 0 42M6 48 19 34M48 6 34 19M84 82 98 73M82 84 73 98"))
    static let shardA = IceGlyph(unitPath: parse("M118 7 136 12 124 20ZM96 28 114 35 101 44ZM68 58 86 67 73 76ZM32 95 45 112 29 107ZM8 118 17 137 6 129Z"))
    static let shardB = IceGlyph(unitPath: parse("M144 4 158 8 148 14ZM111 46 125 53 113 59ZM84 80 98 89 86 95ZM52 110 62 125 50 119ZM19 140 27 155 16 148Z"))
    static let glint = IceGlyph(unitPath: parse("M26 14 30 10 34 14 30 18ZM58 26 62 21 66 26 62 31ZM26 58 31 54 36 58 31 62ZM74 52 77 48 80 52 77 56Z"))

    private static func parse(_ d: String) -> Path {
        var path = Path()
        var command: Character = "M"
        var numbers: [CGFloat] = []
        var token = ""
        var point = CGPoint.zero
        var started = false
        func number() {
            if let value = Double(token) { numbers.append(CGFloat(value)) }
            token = ""
        }
        func draw() {
            if command == "H" {
                for x in numbers {
                    point.x = x
                    path.addLine(to: point)
                }
            } else {
                var index = 0
                while index + 1 < numbers.count {
                    point = CGPoint(x: numbers[index], y: numbers[index + 1])
                    if command == "M" && index == 0 || !started {
                        path.move(to: point)
                        started = true
                    } else {
                        path.addLine(to: point)
                    }
                    index += 2
                }
            }
            numbers = []
        }
        for character in d {
            if character.isLetter {
                number()
                draw()
                if character == "Z" {
                    path.closeSubpath()
                    started = false
                } else {
                    command = character
                }
            } else if character == " " {
                number()
            } else {
                token.append(character)
            }
        }
        number()
        draw()
        return path
    }

    func path(in rect: CGRect) -> Path {
        let scale = rect.width / 180.0
        return unitPath.applying(
            CGAffineTransform(translationX: rect.minX, y: rect.minY).scaledBy(x: scale, y: scale)
        )
    }
}

/// Frost beads hanging from a straight edge.
private struct IceRime: Shape {
    func path(in rect: CGRect) -> Path {
        var path = Path()
        var x = rect.minX + 14
        var tall = true
        while x < rect.maxX {
            let height: CGFloat = tall ? 10 : 7
            path.addEllipse(in: CGRect(x: x - 8, y: rect.minY - height, width: 16, height: height * 2))
            x += 28
            tall.toggle()
        }
        return path
    }
}
private struct IceColors {
    let fill: Color
    let inner: Color
    let line: Color
    let bright: Color

    init(isDark: Bool) {
        fill = QuickPalette.hex(isDark ? 0x72D1FA : 0x94E0FC, isDark ? 0.09 : 0.26)
        inner = QuickPalette.hex(isDark ? 0xC4F3FF : 0xE0F8FF, isDark ? 0.12 : 0.50)
        line = QuickPalette.hex(isDark ? 0x9AE4FF : 0x38BDF8, isDark ? 0.36 : 0.60)
        bright = QuickPalette.hex(isDark ? 0xECFEFF : 0xF0FDFF, isDark ? 0.42 : 0.94)
    }
}

private struct IceCrystalView: View {
    let colors: IceColors
    let grown: CGFloat
    let vein: CGFloat
    let drift: CGFloat

    var body: some View {
        ZStack {
            IceGlyph.deep
                .fill(colors.fill)
                .overlay(IceGlyph.deep.stroke(colors.line.opacity(0.55), lineWidth: 0.5))
                .scaleEffect(1 + 0.05 * drift, anchor: .topLeading)
            IceGlyph.facet
                .fill(colors.fill)
                .overlay(IceGlyph.facet.stroke(colors.line, lineWidth: 0.6))
                .scaleEffect(1 + 0.03 * drift, anchor: .topLeading)
            IceGlyph.inner
                .fill(colors.inner)
                .overlay(IceGlyph.inner.stroke(colors.bright.opacity(0.8), lineWidth: 0.5))
            IceGlyph.vein
                .trim(from: 0, to: vein)
                .stroke(colors.line, style: StrokeStyle(lineWidth: 0.7, lineCap: .round))
            shard(IceGlyph.shardA, x: 9, y: 13)
            shard(IceGlyph.shardB, x: 14, y: 8)
            IceGlyph.glint
                .fill(colors.bright)
                .opacity(0.72 * Double(vein))
        }
        .frame(width: 84, height: 84)
        .scaleEffect(0.62 + 0.38 * grown, anchor: .topLeading)
        .opacity(Double(grown))
    }

    private func shard(_ glyph: IceGlyph, x: CGFloat, y: CGFloat) -> some View {
        glyph
            .fill(colors.inner)
            .overlay(glyph.stroke(colors.line, lineWidth: 0.4))
            .offset(x: x * drift, y: y * drift)
            .opacity(Double(1 - drift))
    }
}

/// Ice growing in from the corners while every client is frozen and drained.
/// It moves only while freezing or thawing and is a still picture in between.
struct QuickIceOverlayView: View {
    let active: Bool
    let isDark: Bool

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var grown: CGFloat = 0
    @State private var vein: CGFloat = 0
    @State private var drift: CGFloat = 0
    @State private var running = false
    @State private var run = 0

    private static let corners: [Alignment] = [.topLeading, .topTrailing, .bottomTrailing, .bottomLeading]

    private func ease(_ duration: Double, _ delay: Double = 0) -> Animation {
        (active
            ? Animation.timingCurve(0.16, 1, 0.3, 1, duration: duration)
            : Animation.timingCurve(0.22, 1, 0.36, 1, duration: duration * 0.62))
            .delay(delay)
    }

    var body: some View {
        let colors = IceColors(isDark: isDark)
        ZStack {
            if active || running {
                RoundedRectangle(cornerRadius: Metric.large, style: .continuous)
                    .strokeBorder(colors.line, lineWidth: 1.5)
                    .opacity(Double(grown))
                    .animation(ease(1.42), value: grown)
                ForEach(0..<2, id: \.self) { index in
                    IceRime()
                        .fill(colors.inner)
                        .frame(height: 6)
                        .padding(.horizontal, 84)
                        .scaleEffect(x: 1, y: grown, anchor: .top)
                        .opacity(0.8 * Double(grown))
                        .scaleEffect(x: 1, y: index == 0 ? 1 : -1)
                        .frame(maxHeight: .infinity, alignment: index == 0 ? .top : .bottom)
                        .animation(ease(1.18, 0.09 + 0.04 * Double(index)), value: grown)
                }
                ForEach(0..<4, id: \.self) { index in
                    let stagger = 0.045 * Double(index)
                    IceCrystalView(colors: colors, grown: grown, vein: vein, drift: drift)
                        .animation(ease(1.26, stagger), value: grown)
                        .animation(ease(1.12, stagger + 0.08), value: vein)
                        .animation(.easeOut(duration: 0.79).delay(stagger), value: drift)
                        .rotationEffect(.degrees(90 * Double(index)))
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: Self.corners[index])
                }
            }
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
        .onAppear { settle(active) }
        .onChange(of: active) { next in
            reduceMotion ? settle(next) : play(next)
        }
    }

    private func still(_ change: () -> Void) {
        var transaction = Transaction()
        transaction.disablesAnimations = true
        withTransaction(transaction, change)
    }

    private func settle(_ on: Bool) {
        run += 1
        still {
            running = false
            grown = on ? 1 : 0
            vein = grown
            drift = 0
        }
    }

    private func play(_ on: Bool) {
        run += 1
        let current = run
        still {
            running = true
            drift = 0
            if on {
                grown = 0
                vein = 0
            }
        }
        DispatchQueue.main.async {
            guard current == run else { return }
            grown = on ? 1 : 0
            vein = grown
            if !on { drift = 1 }
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + (on ? 1.6 : 0.95)) {
            guard current == run else { return }
            still {
                running = false
                drift = 0
            }
        }
    }
}

// MARK: - The panel

struct QuickPanelRootView: View {
    @ObservedObject var store: QuickPanelStore
    @Environment(\.colorScheme) private var systemColorScheme

    private var palette: QuickPalette {
        switch store.model.appearanceMode {
        case "dark": return store.dark
        case "light": return store.light
        default: return systemColorScheme == .dark ? store.dark : store.light
        }
    }

    var body: some View {
        let palette = palette
        let shape = RoundedRectangle(cornerRadius: Metric.large, style: .continuous)
        ZStack(alignment: .bottom) {
            VisualEffectSurface(isDark: palette.isDark)
            palette.ground
            // Behind what is read and pressed. A server's freeze is not of
            // this machine, whose ice is not to melt over it either.
            if !store.model.remote {
                QuickIceOverlayView(active: store.model.freeze.tone == "ice", isDark: palette.isDark)
            }
            VStack(spacing: 0) {
                top(palette).measured(PanelPart.top, PanelPartHeights.self)
                if listed {
                    ScrollView(.vertical) {
                        list(palette)
                            .disabled(store.model.switching)
                            .padding(.horizontal, Metric.inset)
                            .padding(.bottom, Metric.inset)
                            .measured(PanelPart.middle, PanelPartHeights.self)
                    }
                } else {
                    note(palette).disabled(store.model.switching).padding(.horizontal, Metric.inset)
                    Color.clear.frame(height: Metric.inset).measured(PanelPart.margin, PanelPartHeights.self)
                }
                PanelFooter(
                    store: store,
                    controls: store.model.remote ? nil : store.model.controls,
                    switching: store.model.switching,
                    palette: palette
                )
                .equatable()
                .measured(PanelPart.bottom, PanelPartHeights.self)
            }
            PanelToasts(store: store, palette: palette).padding(.bottom, 36)
            if let limit = store.limit {
                LimitSheet(store: store, draft: limit, palette: palette)
                    .id("\(limit.instanceId):\(limit.clientId):\(limit.providerId):\(limit.kind)")
            } else if let provider = store.model.gateway?.providers.first(where: { $0.id == store.detailId }) {
                QuotaSheet(store: store, provider: provider, palette: palette)
            }
        }
        .onPreferenceChange(PanelPartHeights.self) { store.measured($0) }
        .clipShape(shape)
        .overlay(shape.strokeBorder(palette.lineStrong, lineWidth: 0.5))
        .environment(\.colorScheme, palette.isDark ? .dark : .light)
        // In another language it is another panel: parts of it draw themselves
        // again for what Rust tells alone.
        .id(store.model.language)
    }

    private func top(_ palette: QuickPalette) -> some View {
        let model = store.model
        return VStack(spacing: 8) {
            PanelHeader(
                store: store,
                freeze: model.freeze,
                instances: model.instances,
                pinned: model.pinned,
                busy: model.busy,
                palette: palette
            )
            .equatable()
            if let speed = model.speed {
                SpeedCard(speed: speed, dials: store.dialsShown, palette: palette).equatable()
            }
            if !model.clients.isEmpty {
                PlatformTabs(store: store, clients: model.clients, busy: model.busy, palette: palette)
                    .equatable()
            }
            if let gateway = model.gateway {
                GatewayBar(store: store, gateway: gateway, busy: model.busy, palette: palette).equatable()
            }
            if let error = model.standingError {
                Label(error, systemImage: "exclamationmark.triangle.fill")
                    .font(.panel(.sm))
                    .foregroundColor(palette.error)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .padding(.horizontal, Metric.inset)
        .padding(.top, 10)
        .padding(.bottom, 8)
    }

    /// There is something to list; otherwise what to do next stands there.
    private var listed: Bool {
        guard let gateway = store.model.gateway else { return false }
        return !gateway.providers.isEmpty || !gateway.longWaits.isEmpty
    }

    private func list(_ palette: QuickPalette) -> some View {
        let gateway = store.model.gateway
        return VStack(spacing: 8) {
            if let waits = gateway?.longWaits, !waits.isEmpty {
                LongWaits(store: store, waits: waits, all: store.waitsOpen, palette: palette).equatable()
            }
            if gateway?.unattached != nil || gateway?.providers.isEmpty == true {
                note(palette)
            }
            if gateway?.providers.isEmpty == false {
                ProviderList(store: store, palette: palette)
            }
        }
    }

    @ViewBuilder
    private func note(_ palette: QuickPalette) -> some View {
        let model = store.model
        if let gateway = model.gateway {
            let open = { store.openMain("gateway", ["clientId": gateway.clientId]) }
            if let name = gateway.unattached {
                EmptyNote(
                    title: t("尚未接入 \(name)"),
                    detail: t("请先在主窗口导入并接入 \(name)"),
                    button: t("导入并接入"),
                    alone: !listed,
                    palette: palette,
                    action: open
                )
            } else {
                EmptyNote(title: t("尚无供应商"), button: t("添加供应商"), alone: !listed, palette: palette, action: open)
            }
        } else if let absent = model.absent {
            EmptyNote(
                title: absent.title,
                detail: absent.detail,
                busy: absent.busy,
                button: absent.retry ? t("重试") : nil,
                alone: true,
                palette: palette
            ) { store.dispatch("retry", ["instanceId": store.instanceId]) }
        } else {
            EmptyNote(title: t("未显示平台"), button: t("设置平台"), alone: true, palette: palette) {
                store.openMain("settings")
            }
        }
    }
}

final class VelaQuickPanel: NSPanel {
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }
}

/// Where the panel hangs: the edge that stays while its height changes.
private struct PanelAnchor {
    let x: CGFloat
    let width: CGFloat
    /// The top edge under a menu bar, or the bottom edge above the tray.
    let edge: CGFloat
    let hangs: Bool
    let room: CGFloat

    func frame(height: CGFloat) -> NSRect {
        NSRect(x: x, y: hangs ? edge - height : edge, width: width, height: height)
    }
}

final class QuickPanelController: NSObject {
    static let shared = QuickPanelController()

    private let store = QuickPanelStore()
    private var panel: VelaQuickPanel?
    /// None while the panel is away.
    private var anchor: PanelAnchor?
    private weak var statusItem: NSStatusItem?
    private var lastTrayRect: NSRect?
    private var callback: (@convention(c) (UnsafePointer<CChar>?) -> Void)?
    private var globalMouseMonitor: Any?
    private var localKeyMonitor: Any?
    private var observers: [NSObjectProtocol] = []
    private var menuTrackingDepth = 0
    private var fitsAgain = false

    private override init() {
        super.init()
        store.sendAction = { [weak self] payload in self?.emitToRust(payload) }
        store.onFit = { [weak self] in self?.fit() }
    }

    func setCallback(_ cb: @escaping @convention(c) (UnsafePointer<CChar>?) -> Void) {
        callback = cb
    }

    func attachStatusItem(_ raw: UnsafeRawPointer?) {
        guard let raw = raw else { return }
        statusItem = Unmanaged<NSStatusItem>.fromOpaque(raw).takeUnretainedValue()
    }

    var isVisible: Bool { panel?.isVisible ?? false }

    func beginMenuTracking() {
        menuTrackingDepth += 1
    }

    func endMenuTracking() {
        menuTrackingDepth = max(0, menuTrackingDepth - 1)
        if menuTrackingDepth == 0, let panel = panel, panel.isVisible {
            panel.makeKey()
        }
    }

    private var isTrackingPopupOrChild: Bool {
        if menuTrackingDepth > 0 || RunLoop.current.currentMode == .eventTracking { return true }
        guard let panel = panel else { return false }
        return !(panel.childWindows ?? []).isEmpty || NSApp.keyWindow?.parent === panel
    }

    func updateJson(_ jsonPtr: UnsafePointer<CChar>?) {
        guard let jsonPtr = jsonPtr else { return }
        let data = Data(bytes: jsonPtr, count: strlen(jsonPtr))
        if let decoded = try? JSONDecoder().decode(QuickPanelViewModel.self, from: data) {
            store.decodeFailed = false
            store.apply(decoded)
            applyAppearance(decoded.appearanceMode)
            fit()
        } else {
            // Keep the last good view and say why it stopped updating.
            store.decodeFailed = true
        }
    }

    func toggle(jsonPtr: UnsafePointer<CChar>?) -> Bool {
        if isVisible {
            hide(notifyRust: true)
            return false
        }
        updateJson(jsonPtr)
        show()
        return true
    }

    private func show() {
        let panel = ensurePanel()
        panel.title = t("Vela 快捷面板")
        applyAppearance(store.model.appearanceMode)
        anchor = trayAnchor()
        fit(opening: true)
        installMonitors()
        panel.orderFrontRegardless()
        panel.makeKey()
    }

    func hide(notifyRust: Bool) {
        removeMonitors()
        menuTrackingDepth = 0
        anchor = nil
        store.resetTransient()
        panel?.orderOut(nil)
        if notifyRust {
            emitToRust(["op": "panelVisibility", "visible": false])
        }
    }

    private func ensurePanel() -> VelaQuickPanel {
        if let panel = panel { return panel }
        let frame = NSRect(x: 0, y: 0, width: Metric.width, height: PanelFit.least)
        let made = VelaQuickPanel(
            contentRect: frame,
            styleMask: [.borderless, .nonactivatingPanel, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        made.isFloatingPanel = true
        made.level = .popUpMenu
        made.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient]
        made.hidesOnDeactivate = false
        made.isOpaque = false
        made.backgroundColor = .clear
        made.hasShadow = true
        made.isMovable = false

        let hosting = NSHostingView(rootView: QuickPanelRootView(store: store))
        // The window is as high as `fit` makes it, not as SwiftUI would.
        if #available(macOS 13.0, *) { hosting.sizingOptions = [] }
        hosting.frame = frame
        hosting.autoresizingMask = [.width, .height]
        made.contentView = hosting

        let center = NotificationCenter.default
        observers = [
            center.addObserver(forName: NSWindow.didResignKeyNotification, object: made, queue: .main) {
                [weak self] _ in self?.handleDidResignKey()
            },
            center.addObserver(forName: NSColor.systemColorsDidChangeNotification, object: nil, queue: .main) {
                [weak self] _ in self?.store.takeAccent()
            },
            center.addObserver(
                forName: NSApplication.didChangeScreenParametersNotification, object: nil, queue: .main
            ) { [weak self] _ in
                guard let self = self, self.isVisible else { return }
                self.anchor = self.trayAnchor()
                self.fit(opening: true)
            },
        ]
        panel = made
        return made
    }

    private func applyAppearance(_ mode: String) {
        switch mode {
        case "dark": panel?.appearance = NSAppearance(named: .darkAqua)
        case "light": panel?.appearance = NSAppearance(named: .aqua)
        default: panel?.appearance = nil
        }
    }

    // MARK: Place and height

    private func trayRect() -> NSRect? {
        if let button = statusItem?.button, let window = button.window {
            lastTrayRect = window.convertToScreen(button.convert(button.bounds, to: nil))
        }
        return lastTrayRect
    }

    private func isMouseInsideTrayButton() -> Bool {
        trayRect()?.insetBy(dx: -3, dy: -3).contains(NSEvent.mouseLocation) ?? false
    }

    private func trayAnchor() -> PanelAnchor {
        let tray = trayRect()
        let point = tray.map { CGPoint(x: $0.midX, y: $0.minY) } ?? NSEvent.mouseLocation
        let screen = statusItem?.button?.window?.screen
            ?? NSScreen.screens.first(where: { $0.frame.contains(point) })
            ?? NSScreen.main
            ?? NSScreen.screens.first
        let visible = screen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let width = min(Metric.width, visible.width)
        let x = min(max(point.x - width / 2, visible.minX), visible.maxX - width)
        if let tray = tray, tray.minY < visible.midY {
            let edge = max(tray.maxY + 4, visible.minY)
            return PanelAnchor(x: x, width: width, edge: edge, hangs: false, room: visible.maxY - edge)
        }
        let edge = min((tray?.minY ?? visible.maxY) - 4, visible.maxY)
        return PanelAnchor(x: x, width: width, edge: edge, hangs: true, room: edge - visible.minY)
    }

    /// Makes the panel as high as what it holds. What the user changed is
    /// fitted at once, so that nothing is drawn at the old height, and once
    /// more when SwiftUI has laid out what it puts off.
    private func fit(opening: Bool = false) {
        guard let panel = panel, let anchor = anchor, store.drag == nil else { return }
        panel.contentView?.layoutSubtreeIfNeeded()
        let anew = opening || (store.refit && store.settled)
        let height = PanelFit.height(
            wanted: store.wanted,
            shown: panel.frame.height,
            room: anchor.room,
            anew: anew
        )
        let frame = anchor.frame(height: height.rounded(.up))
        if frame != panel.frame {
            panel.setFrame(frame, display: true)
            panel.invalidateShadow()
        }
        guard anew, !fitsAgain else { return }
        fitsAgain = true
        DispatchQueue.main.async { [weak self] in
            guard let self = self else { return }
            self.fit(opening: opening)
            self.fitsAgain = false
            if self.store.settled { self.store.didRefit() }
        }
    }

    // MARK: Coming and going

    private func handleDidResignKey() {
        guard isVisible, !store.model.pinned, !isTrackingPopupOrChild, !isMouseInsideTrayButton() else { return }
        hide(notifyRust: true)
    }

    private func installMonitors() {
        removeMonitors()
        globalMouseMonitor = NSEvent.addGlobalMonitorForEvents(
            matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown]
        ) { [weak self] _ in
            guard let self = self,
                  let panel = self.panel,
                  panel.isVisible,
                  !self.store.model.pinned,
                  !self.isTrackingPopupOrChild else { return }
            let mouse = NSEvent.mouseLocation
            if panel.frame.contains(mouse)
                || (panel.childWindows ?? []).contains(where: { $0.isVisible && $0.frame.contains(mouse) })
                || self.isMouseInsideTrayButton() {
                return
            }
            self.hide(notifyRust: true)
        }
        localKeyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            guard let self = self,
                  let panel = self.panel,
                  panel.isVisible,
                  panel.isKeyWindow,
                  event.keyCode == 53 else { return event } // Escape
            // An input method takes back what it has not yet committed.
            if let text = panel.firstResponder as? NSTextView, text.hasMarkedText() { return event }
            if !self.store.handleEscape() { self.hide(notifyRust: true) }
            return nil
        }
    }

    private func removeMonitors() {
        [globalMouseMonitor, localKeyMonitor].compactMap { $0 }.forEach(NSEvent.removeMonitor)
        globalMouseMonitor = nil
        localKeyMonitor = nil
    }

    private func emitToRust(_ payload: [String: Any]) {
        guard let callback = callback,
              let data = try? JSONSerialization.data(withJSONObject: payload),
              let json = String(data: data, encoding: .utf8) else { return }
        json.withCString { callback($0) }
    }
}

// MARK: - Entry points for Rust

@_cdecl("vela_macos_effective_dark")
public func vela_macos_effective_dark() -> Bool {
    if Thread.isMainThread, let app = NSApp {
        return app.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
    }
    return UserDefaults.standard.string(forKey: "AppleInterfaceStyle") == "Dark"
}

@_cdecl("vela_quick_init")
public func vela_quick_init(
    _ callback: @escaping @convention(c) (UnsafePointer<CChar>?) -> Void,
    _ words: @escaping @convention(c) (UnsafePointer<CChar>?, UnsafePointer<CChar>?) -> UnsafePointer<CChar>?
) {
    dispatchPrecondition(condition: .onQueue(.main))
    // Before the panel's own first words.
    askWords = words
    QuickPanelController.shared.setCallback(callback)
}

@_cdecl("vela_quick_attach_status_item")
public func vela_quick_attach_status_item(_ raw: UnsafeRawPointer?) {
    dispatchPrecondition(condition: .onQueue(.main))
    QuickPanelController.shared.attachStatusItem(raw)
}

@_cdecl("vela_quick_toggle")
public func vela_quick_toggle(_ jsonPtr: UnsafePointer<CChar>?) -> Bool {
    dispatchPrecondition(condition: .onQueue(.main))
    return QuickPanelController.shared.toggle(jsonPtr: jsonPtr)
}

@_cdecl("vela_quick_render")
public func vela_quick_render(_ jsonPtr: UnsafePointer<CChar>?) {
    dispatchPrecondition(condition: .onQueue(.main))
    QuickPanelController.shared.updateJson(jsonPtr)
}

@_cdecl("vela_quick_hide")
public func vela_quick_hide() {
    dispatchPrecondition(condition: .onQueue(.main))
    QuickPanelController.shared.hide(notifyRust: false)
}

@_cdecl("vela_quick_is_visible")
public func vela_quick_is_visible() -> Bool {
    dispatchPrecondition(condition: .onQueue(.main))
    return QuickPanelController.shared.isVisible
}
