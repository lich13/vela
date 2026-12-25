import AppKit
import SwiftUI

// MARK: - ViewModel Contract (Derived 100% in Rust quick_macos.rs)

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
    let error: String?
}

struct ClientTabModel: Codable, Equatable, Identifiable {
    let id: String
    let label: String
    let selected: Bool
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
    let specialOnly: Bool
    let selected: Bool
    let selectLabel: String
    let handoffStatus: String?
    let runtimeAlert: String?
    let faultEventId: String?
    let faultProviderId: String?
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
}

struct QuickPanelViewModel: Codable, Equatable {
    let appearanceMode: String
    let pinned: Bool
    let busy: Bool
    let freeze: FreezeCardModel
    let clients: [ClientTabModel]
    let selectedClient: String?
    let clientVisible: Bool
    let errorBanner: String?
    let noticeBanner: String?
    let gateway: GatewayCardModel?
    let controls: ControlsCardModel
    let limitError: String?
    let limitCloseSeq: UInt64
    let instances: [InstanceTabModel]
    let instanceStatus: String?
    let instanceRetry: Bool
    let remote: Bool
    let speed: SpeedCardModel?

    static let placeholder = QuickPanelViewModel(
        appearanceMode: "system",
        pinned: false,
        busy: false,
        freeze: FreezeCardModel(
            tone: "neutral",
            label: "读取状态",
            buttonLabel: "全局冻结",
            frozen: false,
            disabled: true,
            stages: [],
            error: nil
        ),
        clients: [],
        selectedClient: nil,
        clientVisible: true,
        errorBanner: nil,
        noticeBanner: nil,
        gateway: nil,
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
        instances: [],
        instanceStatus: nil,
        instanceRetry: false,
        remote: false,
        speed: nil
    )
}

// Resilient decoding for remote/server-sourced cards so schema skew degrades safely.
extension FreezeStageModel {
    private enum CodingKeys: String, CodingKey { case name, count }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        name = try c.decodeIfPresent(String.self, forKey: .name) ?? ""
        count = try c.decodeIfPresent(Int.self, forKey: .count) ?? 0
    }
}

extension FreezeCardModel {
    private enum CodingKeys: String, CodingKey {
        case tone, label, buttonLabel, frozen, disabled, stages, error
    }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        tone = try c.decodeIfPresent(String.self, forKey: .tone) ?? "neutral"
        label = try c.decodeIfPresent(String.self, forKey: .label) ?? ""
        buttonLabel = try c.decodeIfPresent(String.self, forKey: .buttonLabel) ?? "全局冻结"
        frozen = try c.decodeIfPresent(Bool.self, forKey: .frozen) ?? false
        disabled = try c.decodeIfPresent(Bool.self, forKey: .disabled) ?? true
        stages = try c.decodeIfPresent([FreezeStageModel].self, forKey: .stages) ?? []
        error = try c.decodeIfPresent(String.self, forKey: .error)
    }
}

extension LongWaitModel {
    private enum CodingKeys: String, CodingKey {
        case requestId, startedAt, providerName, model, startedAtText
        case phaseText, timingText, cancelling, receivedText, rateText
    }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        requestId = try c.decodeIfPresent(String.self, forKey: .requestId) ?? ""
        startedAt = try c.decodeIfPresent(UInt64.self, forKey: .startedAt) ?? 0
        providerName = try c.decodeIfPresent(String.self, forKey: .providerName) ?? ""
        model = try c.decodeIfPresent(String.self, forKey: .model) ?? ""
        startedAtText = try c.decodeIfPresent(String.self, forKey: .startedAtText) ?? ""
        phaseText = try c.decodeIfPresent(String.self, forKey: .phaseText) ?? ""
        timingText = try c.decodeIfPresent(String.self, forKey: .timingText) ?? ""
        cancelling = try c.decodeIfPresent(Bool.self, forKey: .cancelling) ?? false
        receivedText = try c.decodeIfPresent(String.self, forKey: .receivedText)
        rateText = try c.decodeIfPresent(String.self, forKey: .rateText)
    }
}

extension QuotaPlanRowModel {
    private enum CodingKeys: String, CodingKey {
        case id, name, resetText, resetTitle, remainingText, usedText, totalText
    }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decodeIfPresent(Int.self, forKey: .id) ?? 0
        name = try c.decodeIfPresent(String.self, forKey: .name) ?? ""
        resetText = try c.decodeIfPresent(String.self, forKey: .resetText)
        resetTitle = try c.decodeIfPresent(String.self, forKey: .resetTitle)
        remainingText = try c.decodeIfPresent(String.self, forKey: .remainingText) ?? "—"
        usedText = try c.decodeIfPresent(String.self, forKey: .usedText) ?? "—"
        totalText = try c.decodeIfPresent(String.self, forKey: .totalText) ?? "—"
    }
}

extension QuotaSubscriptionDetailModel {
    private enum CodingKeys: String, CodingKey {
        case id, title, statusBadge, expiresText, unitBadge, plans
    }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decodeIfPresent(Int.self, forKey: .id) ?? 0
        title = try c.decodeIfPresent(String.self, forKey: .title) ?? ""
        statusBadge = try c.decodeIfPresent(String.self, forKey: .statusBadge)
        expiresText = try c.decodeIfPresent(String.self, forKey: .expiresText)
        unitBadge = try c.decodeIfPresent(String.self, forKey: .unitBadge)
        plans = try c.decodeIfPresent([QuotaPlanRowModel].self, forKey: .plans) ?? []
    }
}

extension QuotaUsageRowModel {
    private enum CodingKeys: String, CodingKey { case label, requests, tokens, cost }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        label = try c.decodeIfPresent(String.self, forKey: .label) ?? ""
        requests = try c.decodeIfPresent(String.self, forKey: .requests) ?? "—"
        tokens = try c.decodeIfPresent(String.self, forKey: .tokens) ?? "—"
        cost = try c.decodeIfPresent(String.self, forKey: .cost) ?? "—"
    }
}

extension QuotaDetailModel {
    static let empty = QuotaDetailModel(
        keyOnlyBanner: nil,
        headline: "—",
        sourceLabel: nil,
        updatedTime: nil,
        updatedTitle: nil,
        keyWarning: nil,
        errorText: nil,
        subscriptions: [],
        standaloneUnit: nil,
        standalonePlans: [],
        expiryText: nil,
        usageRows: []
    )

    private enum CodingKeys: String, CodingKey {
        case keyOnlyBanner, headline, sourceLabel, updatedTime, updatedTitle
        case keyWarning, errorText, subscriptions, standaloneUnit, standalonePlans
        case expiryText, usageRows
    }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        keyOnlyBanner = try c.decodeIfPresent(String.self, forKey: .keyOnlyBanner)
        headline = try c.decodeIfPresent(String.self, forKey: .headline) ?? "—"
        sourceLabel = try c.decodeIfPresent(String.self, forKey: .sourceLabel)
        updatedTime = try c.decodeIfPresent(String.self, forKey: .updatedTime)
        updatedTitle = try c.decodeIfPresent(String.self, forKey: .updatedTitle)
        keyWarning = try c.decodeIfPresent(String.self, forKey: .keyWarning)
        errorText = try c.decodeIfPresent(String.self, forKey: .errorText)
        subscriptions = try c.decodeIfPresent([QuotaSubscriptionDetailModel].self, forKey: .subscriptions) ?? []
        standaloneUnit = try c.decodeIfPresent(String.self, forKey: .standaloneUnit)
        standalonePlans = try c.decodeIfPresent([QuotaPlanRowModel].self, forKey: .standalonePlans) ?? []
        expiryText = try c.decodeIfPresent(String.self, forKey: .expiryText)
        usageRows = try c.decodeIfPresent([QuotaUsageRowModel].self, forKey: .usageRows) ?? []
    }
}

extension QuotaCardModel {
    static let empty = QuotaCardModel(
        tone: "neutral",
        subscriptionLabel: nil,
        compactValue: "—",
        headline: "—",
        refreshDisabled: false,
        loading: false,
        hasError: false,
        refreshTitle: "",
        detail: .empty
    )

    private enum CodingKeys: String, CodingKey {
        case tone, subscriptionLabel, compactValue, headline
        case refreshDisabled, loading, hasError, refreshTitle, detail
    }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        tone = try c.decodeIfPresent(String.self, forKey: .tone) ?? "neutral"
        subscriptionLabel = try c.decodeIfPresent(String.self, forKey: .subscriptionLabel)
        compactValue = try c.decodeIfPresent(String.self, forKey: .compactValue) ?? "—"
        headline = try c.decodeIfPresent(String.self, forKey: .headline) ?? "—"
        refreshDisabled = try c.decodeIfPresent(Bool.self, forKey: .refreshDisabled) ?? false
        loading = try c.decodeIfPresent(Bool.self, forKey: .loading) ?? false
        hasError = try c.decodeIfPresent(Bool.self, forKey: .hasError) ?? false
        refreshTitle = try c.decodeIfPresent(String.self, forKey: .refreshTitle) ?? ""
        detail = try c.decodeIfPresent(QuotaDetailModel.self, forKey: .detail) ?? .empty
    }
}

extension ProviderCardModel {
    private enum CodingKeys: String, CodingKey {
        case id, name, priority, specialOnly, selected, selectLabel, handoffStatus
        case runtimeAlert, faultEventId, faultProviderId, showCodexPolicies, showNewThreads
        case handoffAfterCompaction, takeNewThreads, concurrencyLabel, maxConcurrency
        case rpmLabel, maxRpm, queued, queueLabel, canMoveUp, canMoveDown, quotaOff, quota
    }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decodeIfPresent(String.self, forKey: .id) ?? ""
        name = try c.decodeIfPresent(String.self, forKey: .name) ?? ""
        priority = try c.decodeIfPresent(String.self, forKey: .priority)
        // A server from before either tells neither: every row is ordinary.
        specialOnly = try c.decodeIfPresent(Bool.self, forKey: .specialOnly) ?? false
        selected = try c.decodeIfPresent(Bool.self, forKey: .selected) ?? false
        selectLabel = try c.decodeIfPresent(String.self, forKey: .selectLabel) ?? "选择"
        handoffStatus = try c.decodeIfPresent(String.self, forKey: .handoffStatus)
        runtimeAlert = try c.decodeIfPresent(String.self, forKey: .runtimeAlert)
        faultEventId = try c.decodeIfPresent(String.self, forKey: .faultEventId)
        faultProviderId = try c.decodeIfPresent(String.self, forKey: .faultProviderId)
        showCodexPolicies = try c.decodeIfPresent(Bool.self, forKey: .showCodexPolicies) ?? false
        showNewThreads = try c.decodeIfPresent(Bool.self, forKey: .showNewThreads) ?? showCodexPolicies
        handoffAfterCompaction = try c.decodeIfPresent(Bool.self, forKey: .handoffAfterCompaction) ?? false
        takeNewThreads = try c.decodeIfPresent(Bool.self, forKey: .takeNewThreads) ?? false
        concurrencyLabel = try c.decodeIfPresent(String.self, forKey: .concurrencyLabel) ?? "0/∞"
        maxConcurrency = try c.decodeIfPresent(UInt32.self, forKey: .maxConcurrency) ?? 0
        rpmLabel = try c.decodeIfPresent(String.self, forKey: .rpmLabel) ?? "0/∞"
        maxRpm = try c.decodeIfPresent(UInt32.self, forKey: .maxRpm) ?? 0
        queued = try c.decodeIfPresent(Bool.self, forKey: .queued) ?? false
        queueLabel = try c.decodeIfPresent(String.self, forKey: .queueLabel) ?? "加入队列"
        canMoveUp = try c.decodeIfPresent(Bool.self, forKey: .canMoveUp) ?? false
        canMoveDown = try c.decodeIfPresent(Bool.self, forKey: .canMoveDown) ?? false
        quotaOff = try c.decodeIfPresent(Bool.self, forKey: .quotaOff) ?? false
        quota = try c.decodeIfPresent(QuotaCardModel.self, forKey: .quota) ?? .empty
    }
}

extension GatewayCardModel {
    private enum CodingKeys: String, CodingKey {
        case clientId, revision, running, statusLabel, mode, modeLabel
        case powerLabel, waitingBadge, longWaits, providers
    }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        clientId = try c.decodeIfPresent(String.self, forKey: .clientId) ?? ""
        revision = try c.decodeIfPresent(String.self, forKey: .revision) ?? ""
        running = try c.decodeIfPresent(Bool.self, forKey: .running) ?? false
        statusLabel = try c.decodeIfPresent(String.self, forKey: .statusLabel) ?? ""
        mode = try c.decodeIfPresent(String.self, forKey: .mode) ?? "manual"
        modeLabel = try c.decodeIfPresent(String.self, forKey: .modeLabel) ?? ""
        powerLabel = try c.decodeIfPresent(String.self, forKey: .powerLabel) ?? ""
        waitingBadge = try c.decodeIfPresent(String.self, forKey: .waitingBadge)
        longWaits = try c.decodeIfPresent([LongWaitModel].self, forKey: .longWaits) ?? []
        providers = try c.decodeIfPresent([ProviderCardModel].self, forKey: .providers) ?? []
    }
}

// MARK: - Design Tokens (Matching src/styles/tokens.css)

struct QuickPalette {
    let isDark: Bool

    var canvas: Color { isDark ? Self.hex(0x070B14) : Self.hex(0xF3F6FC) }
    var surface: Color { isDark ? Self.hex(0x0E1525) : Self.hex(0xFFFFFF) }
    var surfaceSubtle: Color { isDark ? Self.hex(0x121B2F) : Self.hex(0xEDF2FA) }
    var elevated: Color { isDark ? Self.hex(0x17233B) : Self.hex(0xE5ECF7) }
    var ink: Color { isDark ? Self.hex(0xECF2FF) : Self.hex(0x0F172A) }
    var muted: Color { isDark ? Self.hex(0x8EA1C2) : Self.hex(0x526480) }
    var line: Color { isDark ? Self.rgba(148, 174, 219, 0.145) : Self.rgba(15, 23, 42, 0.095) }
    var lineStrong: Color { isDark ? Self.rgba(148, 174, 219, 0.26) : Self.rgba(15, 23, 42, 0.18) }

    var accent: Color { isDark ? Self.hex(0x38BDF8) : Self.hex(0x0369A1) }
    var accentBlue: Color { isDark ? Self.hex(0x60A5FA) : Self.hex(0x2563EB) }
    var accentAmber: Color { isDark ? Self.hex(0xFBBF24) : Self.hex(0xB45309) }
    var accentEmerald: Color { isDark ? Self.hex(0x34D399) : Self.hex(0x047857) }
    var accentViolet: Color { isDark ? Self.hex(0xA78BFA) : Self.hex(0x6D28D9) }
    var accentFuchsia: Color { isDark ? Self.hex(0xE879F9) : Self.hex(0xC026D3) }
    var accentSoft: Color { isDark ? Self.rgba(56, 189, 248, 0.14) : Self.rgba(2, 132, 199, 0.11) }
    var accentBlueSoft: Color { isDark ? Self.rgba(96, 165, 250, 0.14) : Self.rgba(37, 99, 235, 0.10) }
    var accentAmberSoft: Color { isDark ? Self.rgba(251, 191, 36, 0.14) : Self.rgba(180, 83, 9, 0.10) }
    var accentEmeraldSoft: Color { isDark ? Self.rgba(52, 211, 153, 0.14) : Self.rgba(5, 150, 105, 0.10) }
    var accentVioletSoft: Color { isDark ? Self.rgba(167, 139, 250, 0.15) : Self.rgba(109, 40, 217, 0.09) }
    var accentFuchsiaSoft: Color { isDark ? Self.rgba(232, 121, 249, 0.14) : Self.rgba(192, 38, 211, 0.10) }

    var success: Color { isDark ? Self.hex(0x34D399) : Self.hex(0x047857) }
    var warning: Color { isDark ? Self.hex(0xFBBF24) : Self.hex(0xB45309) }
    var warningSoft: Color { isDark ? Self.rgba(251, 191, 36, 0.15) : Self.rgba(217, 119, 6, 0.11) }
    var error: Color { isDark ? Self.hex(0xFB7185) : Self.hex(0xE11D48) }
    var errorSoft: Color { isDark ? Self.rgba(251, 113, 133, 0.15) : Self.rgba(225, 29, 72, 0.10) }
    var iceAccent: Color { isDark ? Self.hex(0x7DD3FC) : Self.hex(0x0284C7) }
    var iceBorder: Color { isDark ? Self.rgba(125, 211, 252, 0.46) : Self.rgba(56, 189, 248, 0.48) }
    var onPrimary: Color { isDark ? Self.hex(0x051322) : Self.hex(0xFFFFFF) }

    func clientColor(_ id: String) -> Color {
        switch id {
        case "claude": return accentBlue
        case "grok": return accentAmber
        case "dsh": return accentEmerald
        case "agy": return accentViolet
        case "pi": return accentFuchsia
        default: return accent
        }
    }

    func clientSoftColor(_ id: String) -> Color {
        switch id {
        case "claude": return accentBlueSoft
        case "grok": return accentAmberSoft
        case "dsh": return accentEmeraldSoft
        case "agy": return accentVioletSoft
        case "pi": return accentFuchsiaSoft
        default: return accentSoft
        }
    }

    // A healthy balance wears its client's colour; only trouble changes it.
    func quotaColor(_ tone: String, clientId: String) -> Color {
        switch tone {
        case "good", "normal": return clientColor(clientId)
        case "warn": return warning
        case "critical": return error
        default: return muted
        }
    }

    func quotaPillFill(_ tone: String, clientId: String) -> Color {
        switch tone {
        case "good", "normal": return clientSoftColor(clientId)
        case "warn": return warningSoft
        case "critical": return errorSoft
        default: return surfaceSubtle
        }
    }

    func quotaPillBorder(_ tone: String, clientId: String) -> Color {
        switch tone {
        case "good", "normal": return clientColor(clientId).opacity(0.32)
        case "warn": return warning.opacity(0.34)
        case "critical": return error.opacity(0.36)
        default: return line
        }
    }

    static func hex(_ value: UInt32, alpha: Double = 1.0) -> Color {
        let r = Double((value >> 16) & 0xFF) / 255.0
        let g = Double((value >> 8) & 0xFF) / 255.0
        let b = Double(value & 0xFF) / 255.0
        return Color(.sRGB, red: r, green: g, blue: b, opacity: alpha)
    }

    static func rgba(_ r: Double, _ g: Double, _ b: Double, _ a: Double) -> Color {
        Color(.sRGB, red: r / 255.0, green: g / 255.0, blue: b / 255.0, opacity: a)
    }
}

// MARK: - Observable Store & Ephemeral Overlay State

private struct QuickPanelVisibleKey: EnvironmentKey {
    static let defaultValue: Bool = true
}

extension EnvironmentValues {
    var quickPanelVisible: Bool {
        get { self[QuickPanelVisibleKey.self] }
        set { self[QuickPanelVisibleKey.self] = newValue }
    }
}

struct LimitPopoverDraft: Equatable {
    let instanceId: String
    let clientId: String
    let providerId: String
    let providerName: String
    let kind: String // "concurrency" | "rpm"
    var value: String
    var expectedRevision: String?
}

struct DragSession: Equatable {
    let instanceId: String
    let clientId: String
    let id: String
    let initialIds: [String]
    let expectedRevision: String
    var currentIds: [String]
}

/// Row heights as laid out, keyed by provider id, for drag targets.
struct ProviderRowHeightKey: PreferenceKey {
    static var defaultValue: [String: CGFloat] = [:]
    static func reduce(value: inout [String: CGFloat], nextValue: () -> [String: CGFloat]) {
        value.merge(nextValue(), uniquingKeysWith: { $1 })
    }
}

struct FreezeStageWidthKey: PreferenceKey {
    static var defaultValue: CGFloat = 368.0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) {
        let next = nextValue()
        if next > 0 { value = next }
    }
}

struct QuickHoverButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        HoverBody(configuration: configuration)
    }

    private struct HoverBody: View {
        let configuration: ButtonStyle.Configuration
        @Environment(\.isEnabled) private var isEnabled
        @State private var hovering = false

        var body: some View {
            configuration.label
                .brightness(isEnabled && hovering ? 0.045 : 0)
                .opacity(isEnabled && configuration.isPressed ? 0.78 : 1.0)
                .animation(.easeOut(duration: 0.10), value: hovering)
                .onHover { hovering = $0 }
        }
    }
}

struct QuickRefreshIconView: View {
    let loading: Bool
    let color: Color
    let fontSize: CGFloat
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.quickPanelVisible) private var panelVisible
    @State private var spinning = false

    private var shouldSpin: Bool {
        loading && panelVisible && !reduceMotion
    }

    var body: some View {
        Image(systemName: "arrow.clockwise")
            .font(.system(size: fontSize, weight: .medium))
            .foregroundColor(color)
            .rotationEffect(.degrees(spinning ? 360 : 0))
            .animation(
                shouldSpin
                    ? .linear(duration: 1.0).repeatForever(autoreverses: false)
                    : .default,
                value: spinning
            )
            .onAppear { spinning = shouldSpin }
            .onChange(of: shouldSpin) { active in spinning = active }
    }
}

final class QuickPanelStore: ObservableObject {
    /// Not published: a height change must not redraw the list by itself.
    var rowHeights: [String: CGFloat] = [:]
    @Published var isVisible: Bool = false
    @Published var decodeFailed: Bool = false
    @Published var model: QuickPanelViewModel = .placeholder
    @Published var limitPopover: LimitPopoverDraft? = nil
    @Published var quotaDetailProviderId: String? = nil
    @Published var quotaUsageExpanded: Bool = false
    @Published var activeDrag: DragSession? = nil

    var sendAction: (([String: Any]) -> Void)?

    var activeInstanceId: String {
        model.instances.first(where: { $0.selected })?.id ?? "local"
    }

    func apply(_ next: QuickPanelViewModel) {
        let prevInstance = activeInstanceId
        let nextInstance = next.instances.first(where: { $0.selected })?.id ?? "local"
        let instanceChanged = prevInstance != nextInstance
        let clientChanged = model.selectedClient != next.selectedClient
        let prevLimitClose = model.limitCloseSeq
        let prevError = model.limitError

        model = next

        if clientChanged || instanceChanged {
            limitPopover = nil
            quotaDetailProviderId = nil
            activeDrag = nil
        }
        if next.gateway == nil {
            activeDrag = nil
        }
        if next.limitCloseSeq != prevLimitClose {
            limitPopover = nil
        } else if limitPopover != nil && next.limitError != nil && next.limitError != prevError {
            limitPopover?.expectedRevision = nil
        }
        if let drag = activeDrag, let gw = next.gateway, drag.expectedRevision != gw.revision {
            activeDrag = nil
        }
        // The detail goes with the provider, and with its quota once turned off.
        if let qid = quotaDetailProviderId,
           next.gateway?.providers.contains(where: { $0.id == qid && !$0.quotaOff }) != true {
            quotaDetailProviderId = nil
        }
    }

    func handleEscape() -> Bool {
        if activeDrag != nil {
            activeDrag = nil
            return true
        }
        if quotaDetailProviderId != nil {
            quotaDetailProviderId = nil
            return true
        }
        if limitPopover != nil {
            limitPopover = nil
            sendAction?(["op": "clearLimitError"])
            return true
        }
        return false
    }

    func resetTransient() {
        activeDrag = nil
        quotaDetailProviderId = nil
        limitPopover = nil
    }

    func dispatch(_ payload: [String: Any]) {
        sendAction?(payload)
    }
}

struct QuickPopupItemSpec {
    let title: String
    let checked: Bool
    let enabled: Bool
    let action: () -> Void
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

final class QuickMenuHostView: NSView {
    var isEnabled: Bool = true
    var openOnLeftClick: Bool = false
    var openOnRightClick: Bool = false
    var accessibilityTitle: String = ""
    var items: () -> [QuickPopupItemSpec] = { [] }

    override func hitTest(_ point: NSPoint) -> NSView? {
        guard let superview = superview, isEnabled else { return nil }
        let local = convert(point, from: superview)
        guard bounds.contains(local) else { return nil }
        if openOnLeftClick {
            return self
        }
        if openOnRightClick, let event = NSApp.currentEvent {
            if event.type == .rightMouseDown
                || (event.type == .leftMouseDown && event.modifierFlags.contains(.control)) {
                return self
            }
        }
        return nil
    }

    override func mouseDown(with event: NSEvent) {
        if openOnRightClick && event.modifierFlags.contains(.control) {
            presentMenu(at: convert(event.locationInWindow, from: nil))
            return
        }
        guard openOnLeftClick else {
            super.mouseDown(with: event)
            return
        }
        let anchor = NSPoint(x: 0, y: isFlipped ? bounds.maxY + 4 : -4)
        presentMenu(at: anchor)
    }

    override func rightMouseDown(with event: NSEvent) {
        guard openOnRightClick else {
            super.rightMouseDown(with: event)
            return
        }
        presentMenu(at: convert(event.locationInWindow, from: nil))
    }

    override func isAccessibilityElement() -> Bool {
        openOnLeftClick
    }

    override func accessibilityRole() -> NSAccessibility.Role? {
        openOnLeftClick ? .popUpButton : nil
    }

    override func accessibilityLabel() -> String? {
        openOnLeftClick ? accessibilityTitle : nil
    }

    override func accessibilityPerformPress() -> Bool {
        guard openOnLeftClick, isEnabled else { return false }
        let anchor = NSPoint(x: 0, y: isFlipped ? bounds.maxY + 4 : -4)
        presentMenu(at: anchor)
        return true
    }

    private func presentMenu(at point: NSPoint) {
        guard isEnabled else { return }
        let specs = items()
        guard !specs.isEmpty else { return }
        let menu = NSMenu()
        menu.autoenablesItems = false
        menu.appearance = window?.effectiveAppearance
        for spec in specs {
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
    let openOnLeftClick: Bool
    let openOnRightClick: Bool
    let accessibilityTitle: String
    let items: () -> [QuickPopupItemSpec]

    func makeNSView(context: Context) -> QuickMenuHostView {
        let view = QuickMenuHostView()
        updateNSView(view, context: context)
        return view
    }

    func updateNSView(_ view: QuickMenuHostView, context: Context) {
        view.isEnabled = isEnabled
        view.openOnLeftClick = openOnLeftClick
        view.openOnRightClick = openOnRightClick
        view.accessibilityTitle = accessibilityTitle
        view.items = items
    }
}

// MARK: - AppKit NSVisualEffectView Wrapper

struct VisualEffectSurface: NSViewRepresentable {
    let isDark: Bool

    func makeNSView(context: Context) -> NSVisualEffectView {
        let view = NSVisualEffectView()
        view.blendingMode = .behindWindow
        view.state = .active
        view.material = isDark ? .hudWindow : .popover
        return view
    }

    func updateNSView(_ view: NSVisualEffectView, context: Context) {
        view.material = isDark ? .hudWindow : .popover
        view.state = .active
    }
}

struct ConnectionTestPulseIcon: View {
    let color: Color

    var body: some View {
        GeometryReader { geo in
            let w = geo.size.width
            let h = geo.size.height
            let sx = w / 24.0
            let sy = h / 24.0
            ZStack {
                Path { p in
                    p.move(to: CGPoint(x: 5 * sx, y: 12 * sy))
                    p.addLine(to: CGPoint(x: 8 * sx, y: 12 * sy))
                    p.addLine(to: CGPoint(x: 11 * sx, y: 6 * sy))
                    p.addLine(to: CGPoint(x: 14 * sx, y: 18 * sy))
                    p.addLine(to: CGPoint(x: 17 * sx, y: 12 * sy))
                    p.addLine(to: CGPoint(x: 19 * sx, y: 12 * sy))
                }
                .stroke(color, style: StrokeStyle(lineWidth: 1.8, lineCap: .round, lineJoin: .round))
                Circle()
                    .strokeBorder(color, lineWidth: 1.6)
                    .frame(width: 3.6 * sx, height: 3.6 * sy)
                    .position(x: 3 * sx, y: 12 * sy)
                Circle()
                    .strokeBorder(color, lineWidth: 1.6)
                    .frame(width: 3.6 * sx, height: 3.6 * sy)
                    .position(x: 21 * sx, y: 12 * sy)
            }
        }
        .frame(width: 14, height: 14)
    }
}

// MARK: - Freeze Card & Header Toolbar

struct QuickFreezeCardView: View {
    let freeze: FreezeCardModel
    let palette: QuickPalette
    let onToggle: () -> Void
    @State private var stageWidth: CGFloat = 368.0

    private var toneColor: Color {
        switch freeze.tone {
        case "red": return palette.error
        case "yellow": return palette.warning
        case "green": return palette.success
        case "ice": return palette.iceAccent
        default: return palette.muted
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 10) {
                HStack(spacing: 8) {
                    Circle()
                        .fill(toneColor)
                        .frame(width: 9, height: 9)
                        .shadow(color: toneColor.opacity(0.55), radius: 4, x: 0, y: 0)
                    Text(freeze.label)
                        .font(.system(size: 16, weight: .semibold))
                        .foregroundColor(toneColor)
                        .lineLimit(1)
                }
                Spacer(minLength: 6)
                Button(action: onToggle) {
                    HStack(spacing: 5) {
                        Image(systemName: freeze.frozen ? "play.fill" : "pause.fill")
                            .font(.system(size: 12, weight: .semibold))
                        Text(freeze.buttonLabel)
                            .font(.system(size: 14, weight: .semibold))
                    }
                    .foregroundColor(freeze.frozen ? palette.onPrimary : palette.ink)
                    .padding(.horizontal, 14)
                    .frame(minWidth: 100, minHeight: 36)
                    .background(
                        Capsule()
                            .fill(freeze.frozen ? palette.accent : palette.surfaceSubtle)
                    )
                    .overlay(
                        Capsule()
                            .strokeBorder(freeze.frozen ? Color.clear : palette.lineStrong, lineWidth: 1)
                    )
                    .contentShape(Rectangle())
                }
                .buttonStyle(QuickHoverButtonStyle())
                .disabled(freeze.disabled)
                .opacity(freeze.disabled ? 0.52 : 1.0)
            }

            if !freeze.stages.isEmpty {
                VStack(alignment: .leading, spacing: 5) {
                    ForEach(Array(stageRows.enumerated()), id: \.offset) { _, row in
                        HStack(spacing: 6) {
                            ForEach(row) { stage in
                                HStack(spacing: 4) {
                                    Text(stage.name)
                                        .foregroundColor(palette.muted)
                                        .lineLimit(1)
                                    Text("\(stage.count)")
                                        .font(.system(size: 14, weight: .semibold).monospacedDigit())
                                        .foregroundColor(palette.ink)
                                        .lineLimit(1)
                                }
                                .font(.system(size: 14))
                                .padding(.horizontal, 8)
                                .padding(.vertical, 2)
                                .background(Capsule().fill(palette.surfaceSubtle))
                                .fixedSize(horizontal: true, vertical: false)
                            }
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(
                    GeometryReader { geo in
                        Color.clear.preference(key: FreezeStageWidthKey.self, value: geo.size.width)
                    }
                )
                .onPreferenceChange(FreezeStageWidthKey.self) { width in
                    if width > 0, abs(width - stageWidth) > 0.5 {
                        stageWidth = width
                    }
                }
            }

            if let err = freeze.error, !err.isEmpty {
                Text(err)
                    .font(.system(size: 12))
                    .foregroundColor(palette.error)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.horizontal, 13)
        .padding(.vertical, 10)
        .background(
            ZStack {
                RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .fill(palette.surface)
                RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .fill(
                        LinearGradient(
                            gradient: Gradient(colors: [
                                toneColor.opacity(freeze.tone == "ice" ? 0.18 : 0.09),
                                Color.clear
                            ]),
                            startPoint: .topLeading,
                            endPoint: .bottomTrailing
                        )
                    )
            }
        )
        .overlay(
            RoundedRectangle(cornerRadius: 16, style: .continuous)
                .strokeBorder(
                    freeze.tone == "ice" ? palette.iceBorder : toneColor.opacity(0.28),
                    lineWidth: freeze.tone == "ice" ? 1.3 : 1.0
                )
        )
        .shadow(
            color: freeze.tone == "ice" ? palette.iceAccent.opacity(0.18) : Color.black.opacity(0.08),
            radius: freeze.tone == "ice" ? 10 : 4,
            x: 0,
            y: 2
        )
    }

    private var stageRows: [[FreezeStageModel]] {
        let maxRowWidth: CGFloat = max(160.0, stageWidth)
        let nameAttrs: [NSAttributedString.Key: Any] = [.font: NSFont.systemFont(ofSize: 14)]
        let countAttrs: [NSAttributedString.Key: Any] = [
            .font: NSFont.monospacedDigitSystemFont(ofSize: 14, weight: .semibold)
        ]
        var rows: [[FreezeStageModel]] = []
        var current: [FreezeStageModel] = []
        var currentWidth: CGFloat = 0
        for stage in freeze.stages {
            let nameWidth = ceil((stage.name as NSString).size(withAttributes: nameAttrs).width)
            let countWidth = ceil(("\(stage.count)" as NSString).size(withAttributes: countAttrs).width)
            let chipWidth = nameWidth + countWidth + 4.0 + 16.0
            let nextWidth = current.isEmpty ? chipWidth : (currentWidth + 6.0 + chipWidth)
            if !current.isEmpty && nextWidth > maxRowWidth {
                rows.append(current)
                current = [stage]
                currentWidth = chipWidth
            } else {
                current.append(stage)
                currentWidth = nextWidth
            }
        }
        if !current.isEmpty {
            rows.append(current)
        }
        return rows
    }
}

/// This machine and the servers: which one the panel shows and acts on.
struct QuickInstanceRowView: View {
    let instances: [InstanceTabModel]
    let status: String?
    let retry: Bool
    let busy: Bool
    let palette: QuickPalette
    let onSelect: (String) -> Void

    var body: some View {
        let active = instances.first(where: { $0.selected })
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 5) {
                Image(systemName: active?.id == "local" ? "desktopcomputer" : "server.rack")
                    .font(.system(size: 11.5, weight: .medium))
                    .foregroundColor(palette.muted)
                Text(active?.label ?? "")
                    .font(.system(size: 12, weight: .medium))
                    .foregroundColor(palette.ink)
                    .lineLimit(1)
                Image(systemName: "chevron.up.chevron.down")
                    .font(.system(size: 9.5, weight: .semibold))
                    .foregroundColor(palette.muted)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
            .background(RoundedRectangle(cornerRadius: 8).fill(palette.surfaceSubtle))
            .accessibilityHidden(true)
            .contentShape(Rectangle())
            .overlay(
                QuickPopupMenuOverlay(
                    isEnabled: !busy,
                    openOnLeftClick: true,
                    openOnRightClick: false,
                    accessibilityTitle: "当前实例：\(active?.label ?? "")",
                    items: {
                        instances.map { tab in
                            QuickPopupItemSpec(
                                title: tab.label,
                                checked: tab.selected,
                                enabled: !tab.selected,
                                action: { onSelect(tab.id) }
                            )
                        }
                    }
                )
            )
            .opacity(busy ? 0.55 : 1.0)

            if let status = status, !status.isEmpty {
                HStack(spacing: 6) {
                    Text(status)
                        .font(.system(size: 11.5))
                        .foregroundColor(retry ? palette.error : palette.muted)
                        .lineLimit(2)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 4)
                    if retry, let active = instances.first(where: { $0.selected }) {
                        Button(action: { onSelect(active.id) }) {
                            Text("重试")
                                .font(.system(size: 11.5, weight: .medium))
                                .foregroundColor(palette.accent)
                                .padding(.horizontal, 8)
                                .padding(.vertical, 3)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(QuickHoverButtonStyle())
                        .disabled(busy)
                    }
                }
                .padding(.horizontal, 8)
            }
        }
    }
}

// MARK: - Speed Card

/// Where a dial's parts stand: its arc runs 240° from the lower left over the
/// top to the lower right, and a level of 0 to 1 is that far along it.
private enum DialGeometry {
    static func angle(_ level: Double) -> Double {
        (150.0 + 240.0 * min(max(level, 0.0), 1.0)) * .pi / 180.0
    }

    /// The centre and radius of the arc that fills `rect` drawn `lineWidth` wide.
    static func fit(_ rect: CGRect, lineWidth: CGFloat) -> (center: CGPoint, radius: CGFloat) {
        let radius = max(0, min((rect.width - lineWidth) / 2.0, (rect.height - lineWidth) / 1.5))
        return (CGPoint(x: rect.midX, y: rect.minY + lineWidth / 2.0 + radius), radius)
    }

    static func point(_ center: CGPoint, _ radius: CGFloat, _ level: Double) -> CGPoint {
        let a = angle(level)
        return CGPoint(x: center.x + radius * CGFloat(cos(a)), y: center.y + radius * CGFloat(sin(a)))
    }
}

/// The stretch of a dial's arc between two levels.
private struct DialArc: Shape {
    var from: Double
    var to: Double
    let lineWidth: CGFloat

    var animatableData: AnimatablePair<Double, Double> {
        get { AnimatablePair(from, to) }
        set {
            from = newValue.first
            to = newValue.second
        }
    }

    func path(in rect: CGRect) -> Path {
        var path = Path()
        guard to > from else { return path }
        let (center, radius) = DialGeometry.fit(rect, lineWidth: lineWidth)
        path.addArc(
            center: center,
            radius: radius,
            startAngle: .radians(DialGeometry.angle(from)),
            endAngle: .radians(DialGeometry.angle(to)),
            clockwise: false
        )
        return path
    }
}

/// A dial's needle at a level: a blade from `inner` to `outer` of the radius,
/// `width` wide where it begins.
private struct DialNeedle: Shape {
    var level: Double
    let lineWidth: CGFloat
    let inner: CGFloat
    let outer: CGFloat
    let width: CGFloat

    var animatableData: Double {
        get { level }
        set { level = newValue }
    }

    func path(in rect: CGRect) -> Path {
        let (center, radius) = DialGeometry.fit(rect, lineWidth: lineWidth)
        let a = DialGeometry.angle(level)
        let along = CGPoint(x: CGFloat(cos(a)), y: CGFloat(sin(a)))
        let across = CGPoint(x: -along.y, y: along.x)
        let base = CGPoint(x: center.x + along.x * radius * inner, y: center.y + along.y * radius * inner)
        let tip = CGPoint(x: center.x + along.x * radius * outer, y: center.y + along.y * radius * outer)
        var path = Path()
        path.move(to: tip)
        path.addLine(to: CGPoint(x: base.x + across.x * width / 2.0, y: base.y + across.y * width / 2.0))
        path.addLine(to: CGPoint(x: base.x - across.x * width / 2.0, y: base.y - across.y * width / 2.0))
        path.closeSubpath()
        return path
    }
}

/// The glow of a needle that is off its rest, breathing while the panel is shown.
private struct DialGlow: View {
    let needle: DialNeedle
    let color: Color
    let still: Bool
    @Environment(\.quickPanelVisible) private var panelVisible

    var body: some View {
        if still || !panelVisible {
            needle
                .fill(color)
                .blur(radius: 3)
                .opacity(0.6)
        } else {
            DialGlowPulse(needle: needle, color: color)
        }
    }
}

private struct DialGlowPulse: View {
    let needle: DialNeedle
    let color: Color
    @State private var bright = false

    var body: some View {
        needle
            .fill(color)
            .blur(radius: 3)
            .opacity(bright ? 0.95 : 0.3)
            .animation(
                .easeInOut(duration: 1.25).repeatForever(autoreverses: true),
                value: bright
            )
            .onAppear { bright = true }
    }
}

/// One dial: an arc lit as far as its level and a needle standing at it.
/// The large one carries its marks, its reading and what it is of inside.
struct QuickSpeedDialView: View {
    let dial: SpeedDialModel
    let marks: [SpeedMarkModel]
    let large: Bool
    let palette: QuickPalette
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var size: CGSize { large ? CGSize(width: 110, height: 78) : CGSize(width: 38, height: 27) }
    private var lineWidth: CGFloat { large ? 6.0 : 3.5 }
    private var tint: Color { large ? palette.accentViolet : palette.clientColor(dial.id) }

    var body: some View {
        let level = min(max(dial.level, 0.0), 1.0)
        let rect = CGRect(origin: .zero, size: size)
        let (center, radius) = DialGeometry.fit(rect, lineWidth: lineWidth)
        let needle = DialNeedle(
            level: level,
            lineWidth: lineWidth,
            inner: large ? 0.70 : 0.0,
            outer: large ? 1.04 : 0.80,
            width: large ? 4.4 : 2.8
        )
        let redline = marks.last?.level ?? 1.0
        ZStack(alignment: .topLeading) {
            DialArc(from: 0, to: 1, lineWidth: lineWidth)
                .stroke(palette.lineStrong, style: StrokeStyle(lineWidth: lineWidth, lineCap: .round))
            if large {
                DialArc(from: redline, to: 1, lineWidth: lineWidth)
                    .stroke(palette.error.opacity(0.42), style: StrokeStyle(lineWidth: lineWidth, lineCap: .round))
            }
            lit(level, center: center)
                .shadow(color: tint.opacity(level > 0 ? 0.6 : 0.0), radius: large ? 6 : 3.5)
            if large {
                ForEach(Array(marks.enumerated()), id: \.offset) { _, mark in
                    Path { path in
                        path.move(to: DialGeometry.point(center, radius - lineWidth / 2.0 - 2.0, mark.level))
                        path.addLine(to: DialGeometry.point(center, radius - lineWidth / 2.0 - 5.5, mark.level))
                    }
                    .stroke(palette.muted.opacity(0.75), style: StrokeStyle(lineWidth: 1.2, lineCap: .round))
                    Text(mark.label)
                        .font(.system(size: 7.5, weight: .medium, design: .rounded).monospacedDigit())
                        .foregroundColor(palette.muted)
                        .fixedSize()
                        .position(DialGeometry.point(center, radius - lineWidth / 2.0 - 12.0, mark.level))
                }
            }
            if level > 0.001 {
                DialGlow(needle: needle, color: large ? palette.error : tint, still: reduceMotion)
            }
            needle.fill(palette.ink)
            if large {
                // Above the needle's reach and below the last mark, so that
                // neither is ever drawn over the reading.
                VStack(spacing: 1) {
                    Text(dial.label)
                        .font(.system(size: 9.5, weight: .medium))
                        .foregroundColor(palette.muted)
                        .lineLimit(1)
                    reading(size: 16, unitSize: 9)
                }
                .frame(width: 54)
                .position(x: center.x, y: center.y + 7)
            } else {
                Circle()
                    .fill(palette.surface)
                    .overlay(Circle().strokeBorder(level > 0 ? tint : palette.muted, lineWidth: 1.3))
                    .frame(width: 5.5, height: 5.5)
                    .position(center)
            }
        }
        .frame(width: size.width, height: size.height)
        .animation(reduceMotion ? nil : .interpolatingSpring(stiffness: 62, damping: 10.5), value: level)
    }

    /// The arc from the dial's rest to its level: the client's colour, or for
    /// the one of every client cool where it begins and hot where it ends.
    @ViewBuilder
    private func lit(_ level: Double, center: CGPoint) -> some View {
        let arc = DialArc(from: 0, to: level, lineWidth: lineWidth)
        let style = StrokeStyle(lineWidth: lineWidth, lineCap: .round)
        if large {
            arc.stroke(
                AngularGradient(
                    gradient: Gradient(stops: [
                        .init(color: palette.accent, location: 0.0),
                        .init(color: palette.accentViolet, location: 0.55),
                        .init(color: palette.error, location: 1.0),
                    ]),
                    center: UnitPoint(x: center.x / size.width, y: center.y / size.height),
                    startAngle: .degrees(150),
                    endAngle: .degrees(390)
                ),
                style: style
            )
        } else {
            arc.stroke(tint, style: style)
        }
    }

    func reading(size: CGFloat, unitSize: CGFloat) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 1) {
            Text(dial.reading)
                .font(.system(size: size, weight: large ? .bold : .semibold, design: .rounded).monospacedDigit())
                .foregroundColor(dial.level > 0 || large ? palette.ink : palette.muted)
            if !dial.unit.isEmpty {
                Text(dial.unit)
                    .font(.system(size: unitSize, weight: .medium, design: .rounded))
                    .foregroundColor(palette.muted)
            }
        }
        .lineLimit(1)
        .minimumScaleFactor(0.75)
    }
}

/// How fast the shown instance is spending: every client together on the
/// large dial, and each client the panel shows on a small one.
struct QuickSpeedCardView: View {
    let speed: SpeedCardModel
    let palette: QuickPalette

    var body: some View {
        HStack(alignment: .center, spacing: 8) {
            QuickSpeedDialView(dial: speed.total, marks: speed.marks, large: true, palette: palette)
                .help(speed.total.exact)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(speed.total.label)
                .accessibilityValue(speed.total.reading + speed.total.unit)

            HStack(alignment: .top, spacing: 0) {
                ForEach(speed.clients) { client in
                    let small = QuickSpeedDialView(dial: client, marks: [], large: false, palette: palette)
                    VStack(spacing: 2) {
                        small
                        Text(client.label)
                            .font(.system(size: 10, weight: .medium))
                            .foregroundColor(palette.muted)
                            .lineLimit(1)
                        small.reading(size: 10.5, unitSize: 8)
                    }
                    .frame(maxWidth: .infinity)
                    .help(client.exact)
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel("\(client.label) 速率")
                    .accessibilityValue(client.reading + client.unit)
                }
            }
            .frame(maxWidth: .infinity)
        }
        .padding(.leading, 9)
        .padding(.trailing, 7)
        .padding(.vertical, 8)
        .background(
            ZStack {
                RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .fill(palette.surface)
                RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .fill(
                        LinearGradient(
                            gradient: Gradient(colors: [
                                palette.accent.opacity(0.10),
                                palette.accentViolet.opacity(0.06),
                                Color.clear,
                            ]),
                            startPoint: .topLeading,
                            endPoint: .bottomTrailing
                        )
                    )
            }
        )
        .overlay(
            RoundedRectangle(cornerRadius: 16, style: .continuous)
                .strokeBorder(palette.line, lineWidth: 1)
        )
    }
}

struct QuickToolbarView: View {
    let clients: [ClientTabModel]
    let pinned: Bool
    let busy: Bool
    let palette: QuickPalette
    let onSelectClient: (String) -> Void
    let onTogglePin: () -> Void
    let onClose: () -> Void

    var body: some View {
        HStack(spacing: 6) {
            if !clients.isEmpty {
                // A tab is as wide as its name at least, and what is left of
                // the row is shared out: six tabs at equal width would cut
                // "Claude" short in a 420pt panel.
                HStack(spacing: 2) {
                    ForEach(clients) { tab in
                        Button(action: { onSelectClient(tab.id) }) {
                            Text(tab.label)
                                .font(.system(size: 12.5, weight: tab.selected ? .semibold : .medium))
                                .foregroundColor(tab.selected ? palette.clientColor(tab.id) : palette.muted)
                                .lineLimit(1)
                                .fixedSize(horizontal: true, vertical: false)
                                .frame(maxWidth: .infinity)
                                .padding(.vertical, 5)
                                .padding(.horizontal, 6)
                                .background(
                                    Capsule()
                                        .fill(tab.selected ? palette.surface : Color.clear)
                                )
                                .overlay(
                                    Capsule()
                                        .strokeBorder(tab.selected ? palette.line : Color.clear, lineWidth: 1)
                                )
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(QuickHoverButtonStyle())
                        .disabled(busy)
                    }
                }
                .padding(2)
                .background(Capsule().fill(palette.surfaceSubtle))
            } else {
                Spacer(minLength: 0)
            }

            Button(action: onTogglePin) {
                Image(systemName: pinned ? "pin.fill" : "pin")
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundColor(pinned ? palette.accent : palette.muted)
                    .frame(width: 28, height: 28)
                    .background(Capsule().fill(pinned ? palette.accentSoft : Color.clear))
                    .contentShape(Rectangle())
            }
            .buttonStyle(QuickHoverButtonStyle())
            .accessibilityLabel(pinned ? "取消固定面板" : "固定面板")
            .help(pinned ? "取消固定面板" : "固定面板")

            Button(action: onClose) {
                Image(systemName: "xmark")
                    .font(.system(size: 12.5, weight: .semibold))
                    .foregroundColor(palette.muted)
                    .frame(width: 28, height: 28)
                    .contentShape(Rectangle())
            }
            .buttonStyle(QuickHoverButtonStyle())
            .accessibilityLabel("关闭快捷面板")
            .help("关闭快捷面板")
        }
        .padding(.horizontal, 6)
        .padding(.vertical, 4)
        .frame(minHeight: 38)
        .background(Capsule().fill(palette.surface))
        .overlay(Capsule().strokeBorder(palette.line, lineWidth: 1))
    }
}

// MARK: - Gateway Bar, Long Waits & Provider Rows

struct QuickGatewayBarView: View {
    let gateway: GatewayCardModel
    let busy: Bool
    let palette: QuickPalette
    let onToggleMode: () -> Void
    let onTogglePower: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            HStack(spacing: 6) {
                Circle()
                    .fill(gateway.running ? palette.success : palette.muted)
                    .frame(width: 7, height: 7)
                Text(gateway.statusLabel)
                    .font(.system(size: 12.5, weight: .semibold))
                    .foregroundColor(gateway.running ? palette.success : palette.muted)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 4)
            .background(
                Capsule()
                    .fill(gateway.running ? palette.success.opacity(0.13) : palette.surfaceSubtle)
            )
            .overlay(
                Capsule()
                    .strokeBorder(gateway.running ? palette.success.opacity(0.30) : palette.line, lineWidth: 1)
            )

            Spacer(minLength: 4)

            Button(action: onToggleMode) {
                Text(gateway.modeLabel)
                    .font(.system(size: 12, weight: .medium))
                    .foregroundColor(gateway.mode == "auto" ? palette.accent : palette.muted)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 4)
                    .background(
                        Capsule()
                            .fill(gateway.mode == "auto" ? palette.accentSoft : palette.surfaceSubtle)
                    )
                    .overlay(
                        Capsule()
                            .strokeBorder(gateway.mode == "auto" ? palette.accent.opacity(0.34) : palette.line, lineWidth: 1)
                    )
                    .contentShape(Rectangle())
            }
            .buttonStyle(QuickHoverButtonStyle())
            .disabled(busy)

            Button(action: onTogglePower) {
                Image(systemName: "power")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundColor(gateway.running ? palette.accent : palette.ink)
                    .frame(width: 28, height: 28)
                    .background(Capsule().fill(palette.surfaceSubtle))
                    .overlay(Capsule().strokeBorder(palette.line, lineWidth: 1))
                    .contentShape(Rectangle())
            }
            .buttonStyle(QuickHoverButtonStyle())
            .disabled(busy)
            .opacity(busy ? 0.45 : 1.0)
            .accessibilityLabel(gateway.powerLabel)
            .help(gateway.powerLabel)
        }
        .padding(.horizontal, 11)
        .padding(.vertical, 7)
        .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(palette.surface))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(palette.line, lineWidth: 1))
    }
}

struct QuickLongWaitsView: View {
    let waits: [LongWaitModel]
    let palette: QuickPalette
    let onCancel: (String) -> Void

    @ViewBuilder
    private var rowsContent: some View {
        VStack(spacing: 0) {
            ForEach(Array(waits.enumerated()), id: \.element.id) { idx, item in
                VStack(alignment: .leading, spacing: 5) {
                    HStack(spacing: 8) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(item.providerName)
                                .font(.system(size: 13, weight: .semibold))
                                .foregroundColor(palette.ink)
                                .lineLimit(1)
                            Text(item.model)
                                .font(.system(size: 12))
                                .foregroundColor(palette.muted)
                                .lineLimit(1)
                        }
                        Spacer(minLength: 4)
                        Button(action: { onCancel(item.requestId) }) {
                            Text(item.cancelling ? "重发中…" : "重发")
                                .font(.system(size: 12, weight: .medium))
                                .foregroundColor(palette.ink)
                                .padding(.horizontal, 11)
                                .frame(height: 28)
                                .background(Capsule().fill(palette.surfaceSubtle))
                                .overlay(Capsule().strokeBorder(palette.line, lineWidth: 1))
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(QuickHoverButtonStyle())
                        .disabled(item.cancelling)
                    }
                    HStack(spacing: 8) {
                        Text(item.startedAtText)
                            .font(.system(size: 12).monospacedDigit())
                        Spacer(minLength: 4)
                        Text(item.phaseText)
                            .font(.system(size: 12))
                    }
                    .foregroundColor(palette.muted)
                    // This attempt, the whole request and what is left of its
                    // budget have a line to themselves.
                    Text(item.timingText)
                        .font(.system(size: 12).monospacedDigit())
                        .foregroundColor(palette.muted)
                        .lineLimit(1)
                    if let received = item.receivedText, let rate = item.rateText {
                        HStack(spacing: 8) {
                            Text(received)
                            Spacer(minLength: 4)
                            Text(rate)
                        }
                        .font(.system(size: 12).monospacedDigit())
                        .foregroundColor(palette.muted)
                    }
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 9)
                if idx + 1 < waits.count {
                    Rectangle().fill(palette.line).frame(height: 1)
                }
            }
        }
    }

    var body: some View {
        Group {
            if waits.count > 2 {
                ScrollView(.vertical, showsIndicators: true) {
                    rowsContent
                }
                .frame(maxHeight: 220)
            } else {
                rowsContent
            }
        }
        .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(palette.surface))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(palette.line, lineWidth: 1))
    }
}

struct QuickProviderRowView: View {
    @ObservedObject var store: QuickPanelStore
    let provider: ProviderCardModel
    let gatewayRevision: String
    let clientId: String
    let rowDisabled: Bool
    let isDragging: Bool
    let palette: QuickPalette
    let onDragChanged: (CGFloat) -> Void
    let onDragEnded: () -> Void
    let onMoveByStep: (Int) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            // Row 1: Main controls
            HStack(spacing: 4) {
                Image(systemName: "line.3.horizontal")
                    .font(.system(size: 12, weight: .medium))
                    .foregroundColor(palette.muted)
                    .frame(width: 18, height: 24)
                    .contentShape(Rectangle())
                    .gesture(
                        DragGesture(minimumDistance: 8, coordinateSpace: .named("providerList"))
                            .onChanged { value in
                                if !rowDisabled {
                                    onDragChanged(value.translation.height)
                                }
                            }
                            .onEnded { _ in
                                onDragEnded()
                            }
                    )
                    .overlay(
                        QuickPopupMenuOverlay(
                            isEnabled: !rowDisabled,
                            openOnLeftClick: false,
                            openOnRightClick: true,
                            accessibilityTitle: "排序 \(provider.name)",
                            items: {
                                [
                                    QuickPopupItemSpec(
                                        title: "上移",
                                        checked: false,
                                        enabled: !rowDisabled && provider.canMoveUp,
                                        action: { onMoveByStep(-1) }
                                    ),
                                    QuickPopupItemSpec(
                                        title: "下移",
                                        checked: false,
                                        enabled: !rowDisabled && provider.canMoveDown,
                                        action: { onMoveByStep(1) }
                                    )
                                ]
                            }
                        )
                    )
                    .help("拖动排序（右键可上移/下移）")

                if let priority = provider.priority {
                    Text(priority)
                        .font(.system(size: 11, weight: .semibold).monospacedDigit())
                        .foregroundColor(provider.selected ? palette.accent : palette.accentBlue)
                        .padding(.horizontal, 5)
                        .frame(minWidth: 23, minHeight: 20)
                        .background(
                            Capsule().fill(
                                provider.selected
                                    ? AnyShapeStyle(
                                        LinearGradient(
                                            colors: [palette.accentSoft, palette.accentBlueSoft],
                                            startPoint: .topLeading,
                                            endPoint: .bottomTrailing
                                        )
                                    )
                                    : AnyShapeStyle(palette.surfaceSubtle)
                            )
                        )
                        .overlay(
                            Capsule()
                                .strokeBorder(
                                    provider.selected ? palette.accent.opacity(0.34) : palette.line,
                                    lineWidth: 1
                                )
                        )
                        .fixedSize(horizontal: true, vertical: false)
                } else if provider.specialOnly {
                    // No place among the priorities: it takes only what it takes over.
                    Text("仅特殊请求")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundColor(palette.muted)
                        .padding(.horizontal, 6)
                        .frame(minHeight: 20)
                        .background(Capsule().fill(palette.surfaceSubtle))
                        .overlay(Capsule().strokeBorder(palette.line, lineWidth: 1))
                        .fixedSize(horizontal: true, vertical: false)
                }

                Text(provider.name)
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundColor(palette.ink)
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .help(provider.name)

                // Compact Quota Pill: the amount with its unit, never cut short (the
                // name gives way); the subscription title stays in the tooltip and
                // the detail overlay. A provider whose quota is turned off shows
                // neither the pill nor the button that refreshes it.
                if !provider.quotaOff {
                    HStack(spacing: 2) {
                        Button(action: {
                            store.quotaUsageExpanded = false
                            store.quotaDetailProviderId = provider.id
                        }) {
                            Text(provider.quota.compactValue)
                                .font(.system(size: 12, weight: .semibold).monospacedDigit())
                                .foregroundColor(palette.quotaColor(provider.quota.tone, clientId: clientId))
                                .lineLimit(1)
                                .padding(.horizontal, 6.5)
                                .frame(height: 22)
                                .background(
                                    Capsule().fill(palette.quotaPillFill(provider.quota.tone, clientId: clientId))
                                )
                                .overlay(
                                    Capsule().strokeBorder(
                                        palette.quotaPillBorder(provider.quota.tone, clientId: clientId),
                                        lineWidth: 1
                                    )
                                )
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(QuickHoverButtonStyle())
                        .help(
                            [provider.quota.subscriptionLabel, provider.quota.headline]
                                .compactMap { $0 }
                                .joined(separator: " · ")
                        )

                        Button(action: {
                            store.dispatch([
                                "op": "refreshQuota",
                                "id": provider.id,
                                "instanceId": store.activeInstanceId,
                                "clientId": clientId
                            ])
                        }) {
                            QuickRefreshIconView(
                                loading: provider.quota.loading,
                                color: provider.quota.hasError ? palette.error : palette.muted,
                                fontSize: 11
                            )
                            .frame(width: 20, height: 22)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(QuickHoverButtonStyle())
                        .disabled(provider.quota.refreshDisabled)
                        .opacity(provider.quota.refreshDisabled ? 0.42 : 1.0)
                        .accessibilityLabel("刷新 \(provider.name) 额度")
                        .help(provider.quota.refreshTitle)
                    }
                    .fixedSize(horizontal: true, vertical: false)
                }

                // Select Button: not for a provider that takes no ordinary request.
                Button(action: {
                    store.dispatch([
                        "op": "selectProvider",
                        "id": provider.id,
                        "instanceId": store.activeInstanceId,
                        "clientId": clientId
                    ])
                }) {
                    HStack(spacing: 3) {
                        if provider.selected {
                            Image(systemName: "checkmark")
                                .font(.system(size: 10.5, weight: .bold))
                        }
                        Text(provider.selectLabel)
                            .font(.system(size: 11.5, weight: .semibold))
                            .lineLimit(1)
                    }
                    .foregroundColor(provider.selected ? palette.accent : palette.ink)
                    .padding(.horizontal, 7)
                    .frame(height: 26)
                    .background(Capsule().fill(provider.selected ? palette.accentSoft : palette.surfaceSubtle))
                    .overlay(
                        Capsule()
                            .strokeBorder(provider.selected ? palette.accent.opacity(0.42) : palette.line, lineWidth: 1)
                    )
                    .contentShape(Rectangle())
                }
                .buttonStyle(QuickHoverButtonStyle())
                .disabled(rowDisabled || provider.specialOnly)
                .opacity(provider.specialOnly ? 0.42 : 1.0)
                .fixedSize(horizontal: true, vertical: false)

                // Reset Circuit
                iconCircleButton("arrow.counterclockwise", help: "重置熔断", label: "\(provider.name) 重置熔断") {
                    store.dispatch([
                        "op": "resetProvider",
                        "id": provider.id,
                        "instanceId": store.activeInstanceId,
                        "clientId": clientId
                    ])
                }

                // Edit API -> Main Window
                iconCircleButton("square.and.pencil", help: "编辑 API", label: "\(provider.name) 编辑 API") {
                    store.dispatch([
                        "op": "openMain",
                        "page": "gateway",
                        "providerId": provider.id,
                        "clientId": clientId,
                        "providerAction": "edit"
                    ])
                }

                // Connection Testing -> Main Window
                Button(action: {
                    store.dispatch([
                        "op": "openMain",
                        "page": "gateway",
                        "providerId": provider.id,
                        "clientId": clientId,
                        "providerAction": "testing"
                    ])
                }) {
                    ConnectionTestPulseIcon(color: palette.muted)
                        .frame(width: 24, height: 24)
                        .background(Capsule().fill(palette.surfaceSubtle.opacity(0.6)))
                        .contentShape(Rectangle())
                }
                .buttonStyle(QuickHoverButtonStyle())
                .disabled(rowDisabled)
                .accessibilityLabel("\(provider.name) 连接测试")
                .help("连接测试")
            }

            if let handoff = provider.handoffStatus, !handoff.isEmpty {
                Text(handoff)
                    .font(.system(size: 11.5, weight: .medium))
                    .foregroundColor(palette.accentBlue)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 2)
                    .background(Capsule().fill(palette.accentBlue.opacity(0.13)))
                    .padding(.top, 5)
                    .padding(.leading, 22)
            }

            if let alert = provider.runtimeAlert, !alert.isEmpty {
                Button(action: {
                    var payload: [String: Any] = [
                        "op": "openMain",
                        "page": "logs",
                        "clientId": clientId
                    ]
                    if let eid = provider.faultEventId {
                        payload["eventId"] = eid
                    }
                    if let pid = provider.faultProviderId {
                        payload["providerId"] = pid
                    }
                    store.dispatch(payload)
                }) {
                    Text(alert)
                        .font(.system(size: 11.5, weight: .medium).monospacedDigit())
                        .foregroundColor(palette.warning)
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 3)
                        .background(
                            RoundedRectangle(cornerRadius: 7, style: .continuous)
                                .fill(palette.warningSoft)
                        )
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .padding(.top, 5)
                .padding(.leading, 22)
            }

            Rectangle()
                .fill(palette.line)
                .frame(height: 1)
                .padding(.vertical, 7)

            // Row 2: Secondary 5-control bar (nowrap, never clips in 420pt)
            HStack(spacing: 4) {
                if provider.showCodexPolicies {
                    policyChip("压缩后", active: provider.handoffAfterCompaction) {
                        store.dispatch([
                            "op": "toggleProviderPolicy",
                            "id": provider.id,
                            "field": "handoffAfterCompaction",
                            "instanceId": store.activeInstanceId,
                            "clientId": clientId
                        ])
                    }
                }
                if provider.showNewThreads {
                    policyChip("新线程", active: provider.takeNewThreads) {
                        store.dispatch([
                            "op": "toggleProviderPolicy",
                            "id": provider.id,
                            "field": "takeNewThreads",
                            "instanceId": store.activeInstanceId,
                            "clientId": clientId
                        ])
                    }
                }

                secondaryChip(
                    title: provider.concurrencyLabel,
                    icon: nil,
                    active: store.limitPopover?.providerId == provider.id && store.limitPopover?.kind == "concurrency"
                ) {
                    openLimit("concurrency", initial: provider.maxConcurrency)
                }

                secondaryChip(
                    title: provider.rpmLabel,
                    icon: "speedometer",
                    active: store.limitPopover?.providerId == provider.id && store.limitPopover?.kind == "rpm"
                ) {
                    openLimit("rpm", initial: provider.maxRpm)
                }

                Spacer(minLength: 0)

                queueChip(
                    title: provider.queueLabel,
                    queued: provider.queued
                ) {
                    store.dispatch([
                        "op": "toggleProviderQueue",
                        "id": provider.id,
                        "instanceId": store.activeInstanceId,
                        "clientId": clientId
                    ])
                }
            }
        }
        .padding(.horizontal, 11)
        .padding(.vertical, 9)
        .background(
            ZStack {
                RoundedRectangle(cornerRadius: 14, style: .continuous)
                    .fill(palette.surface)
                if provider.selected {
                    RoundedRectangle(cornerRadius: 14, style: .continuous)
                        .fill(
                            LinearGradient(
                                stops: [
                                    .init(color: palette.accentSoft, location: 0.0),
                                    .init(color: palette.accentBlueSoft, location: 0.64),
                                    .init(color: palette.accentVioletSoft, location: 1.0)
                                ],
                                startPoint: .topLeading,
                                endPoint: .bottomTrailing
                            )
                        )
                }
            }
        )
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .strokeBorder(
                    isDragging
                        ? palette.accent
                        : (provider.selected ? palette.accent.opacity(0.50) : palette.line),
                    lineWidth: isDragging ? 1.4 : 1.0
                )
        )
        .opacity(isDragging ? 0.92 : 1.0)
    }

    private func openLimit(_ kind: String, initial: UInt32) {
        if store.limitPopover?.providerId == provider.id && store.limitPopover?.kind == kind {
            store.limitPopover = nil
            store.dispatch(["op": "clearLimitError"])
        } else {
            store.dispatch(["op": "clearLimitError"])
            store.limitPopover = LimitPopoverDraft(
                instanceId: store.activeInstanceId,
                clientId: clientId,
                providerId: provider.id,
                providerName: provider.name,
                kind: kind,
                value: String(initial),
                expectedRevision: gatewayRevision
            )
        }
    }

    private func iconCircleButton(_ symbol: String, help: String, label: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: 12, weight: .medium))
                .foregroundColor(palette.muted)
                .frame(width: 24, height: 24)
                .background(Capsule().fill(palette.surfaceSubtle.opacity(0.6)))
                .contentShape(Rectangle())
        }
        .buttonStyle(QuickHoverButtonStyle())
        .disabled(rowDisabled)
        .accessibilityLabel(label)
        .help(help)
    }

    private func policyChip(_ label: String, active: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 3.5) {
                Circle()
                    .fill(active ? palette.accent : palette.muted.opacity(0.55))
                    .frame(width: 5.5, height: 5.5)
                Text(label)
                    .font(.system(size: 11.5, weight: .medium))
                    .lineLimit(1)
            }
            .foregroundColor(active ? palette.accent : palette.muted)
            .padding(.horizontal, 6)
            .frame(height: 24)
            .background(Capsule().fill(active ? palette.accentSoft : palette.surfaceSubtle))
            .overlay(Capsule().strokeBorder(active ? palette.accent.opacity(0.35) : palette.line, lineWidth: 1))
            .contentShape(Rectangle())
        }
        .buttonStyle(QuickHoverButtonStyle())
        .disabled(rowDisabled)
        .fixedSize(horizontal: true, vertical: false)
    }

    private func secondaryChip(title: String, icon: String?, active: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 3.5) {
                if let icon = icon {
                    Image(systemName: icon)
                        .font(.system(size: 10, weight: .semibold))
                }
                Text(title)
                    .font(.system(size: 11.5, weight: .medium).monospacedDigit())
                    .lineLimit(1)
            }
            .foregroundColor(active ? palette.accent : palette.ink)
            .padding(.horizontal, 6.5)
            .frame(height: 24)
            .background(Capsule().fill(active ? palette.accentSoft : palette.surfaceSubtle))
            .overlay(Capsule().strokeBorder(active ? palette.accent.opacity(0.38) : palette.line, lineWidth: 1))
            .contentShape(Rectangle())
        }
        .buttonStyle(QuickHoverButtonStyle())
        .disabled(rowDisabled)
        .fixedSize(horizontal: true, vertical: false)
    }

    private func queueChip(title: String, queued: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            ZStack {
                HStack(spacing: 3.5) {
                    Image(systemName: "plus")
                        .font(.system(size: 10, weight: .semibold))
                    Text("加入队列")
                        .font(.system(size: 11.5, weight: .medium))
                        .lineLimit(1)
                }
                .hidden()
                .accessibilityHidden(true)

                HStack(spacing: 3.5) {
                    Image(systemName: queued ? "checkmark" : "plus")
                        .font(.system(size: 10, weight: .semibold))
                    Text(title)
                        .font(.system(size: 11.5, weight: .medium))
                        .lineLimit(1)
                }
            }
            .foregroundColor(queued ? palette.accent : palette.ink)
            .padding(.horizontal, 6.5)
            .frame(height: 24)
            .background(Capsule().fill(queued ? palette.accentSoft : palette.surfaceSubtle))
            .overlay(Capsule().strokeBorder(queued ? palette.accent.opacity(0.38) : palette.line, lineWidth: 1))
            .contentShape(Rectangle())
        }
        .buttonStyle(QuickHoverButtonStyle())
        .disabled(rowDisabled)
        .fixedSize(horizontal: true, vertical: false)
    }
}

// MARK: - Controls Dock, Overlays & Root View

struct QuickControlsDockView: View {
    let controls: ControlsCardModel
    let palette: QuickPalette
    let dispatch: ([String: Any]) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let powerErr = controls.powerError, !powerErr.isEmpty {
                HStack(spacing: 6) {
                    Text(powerErr)
                        .font(.system(size: 12))
                        .foregroundColor(palette.error)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 4)
                    Button(action: { dispatch(["op": "dismissPowerError"]) }) {
                        Image(systemName: "xmark")
                            .font(.system(size: 11, weight: .semibold))
                            .foregroundColor(palette.error)
                            .frame(width: 20, height: 20)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(QuickHoverButtonStyle())
                    .accessibilityLabel("关闭电源错误提示")
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
                .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(palette.errorSoft))
            }

            if controls.showClamshell {
                VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 8) {
                        Image(systemName: "moon")
                            .font(.system(size: 12.5, weight: .medium))
                            .foregroundColor(palette.muted)
                        Text("合盖不休眠")
                            .font(.system(size: 12, weight: .medium))
                            .foregroundColor(palette.ink)
                        Spacer(minLength: 8)
                        Toggle(
                            "",
                            isOn: Binding(
                                get: { controls.clamshellEnabled },
                                set: { _ in dispatch(["op": "toggleClamshell"]) }
                            )
                        )
                        .labelsHidden()
                        .accessibilityLabel("合盖不休眠")
                        .toggleStyle(.switch)
                        .controlSize(.small)
                        .disabled(controls.clamshellDisabled)
                    }
                    .padding(.horizontal, 4)

                    if let readErr = controls.clamshellReadError, !readErr.isEmpty {
                        Text(readErr)
                            .font(.system(size: 11.5))
                            .foregroundColor(palette.error)
                            .padding(.horizontal, 4)
                    }
                }
            }

            HStack(spacing: 7) {
                forceQuitButton(target: "codex", label: "ChatGPT / Codex")
                forceQuitButton(target: "claude", label: "Claude Code")
            }
        }
        .padding(.horizontal, 11)
        .padding(.vertical, 9)
        .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(palette.surface))
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(palette.line, lineWidth: 1))
    }

    private func forceQuitButton(target: String, label: String) -> some View {
        let isBusy = controls.quitBusy == target
        let anyBusy = controls.quitBusy != nil
        return Button(action: {
            dispatch(["op": "forceQuit", "target": target])
        }) {
            HStack(spacing: 6) {
                Image(systemName: "power")
                    .font(.system(size: 11.5, weight: .semibold))
                Text(isBusy ? "正在退出…" : "退出 \(label)")
                    .font(.system(size: 12, weight: .medium))
                    .lineLimit(1)
            }
            .foregroundColor(palette.ink)
            .frame(maxWidth: .infinity, minHeight: 32)
            .padding(.horizontal, 6)
            .background(Capsule().fill(palette.surfaceSubtle))
            .overlay(Capsule().strokeBorder(palette.line, lineWidth: 1))
            .contentShape(Rectangle())
        }
        .buttonStyle(QuickHoverButtonStyle())
        .disabled(anyBusy)
        .opacity(anyBusy ? 0.55 : 1.0)
    }
}

struct QuickLimitOverlayView: View {
    @ObservedObject var store: QuickPanelStore
    let draft: LimitPopoverDraft
    let palette: QuickPalette
    @State private var textValue: String
    @FocusState private var isFieldFocused: Bool

    init(store: QuickPanelStore, draft: LimitPopoverDraft, palette: QuickPalette) {
        self.store = store
        self.draft = draft
        self.palette = palette
        self._textValue = State(initialValue: draft.value)
    }

    var body: some View {
        ZStack {
            Color.black.opacity(palette.isDark ? 0.34 : 0.16)
                .contentShape(Rectangle())
                .onTapGesture {
                    store.limitPopover = nil
                    store.dispatch(["op": "clearLimitError"])
                }

            VStack(alignment: .leading, spacing: 10) {
                Text("\(draft.providerName) · \(draft.kind == "rpm" ? "RPM 上限" : "并发上限")")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundColor(palette.ink)
                    .lineLimit(1)

                VStack(alignment: .leading, spacing: 5) {
                    Text("上限（0 不限）")
                        .font(.system(size: 12))
                        .foregroundColor(palette.muted)

                    TextField("0", text: $textValue, onCommit: { submit() })
                        .focused($isFieldFocused)
                        .textFieldStyle(.plain)
                        .font(.system(size: 13, weight: .medium).monospacedDigit())
                        .foregroundColor(palette.ink)
                        .padding(.horizontal, 9)
                        .frame(height: 30)
                        .background(RoundedRectangle(cornerRadius: 9, style: .continuous).fill(palette.surfaceSubtle))
                        .overlay(RoundedRectangle(cornerRadius: 9, style: .continuous).strokeBorder(palette.lineStrong, lineWidth: 1))
                        .onAppear {
                            DispatchQueue.main.async {
                                isFieldFocused = true
                            }
                        }
                }

                if let err = store.model.limitError, !err.isEmpty {
                    Text(err)
                        .font(.system(size: 12))
                        .foregroundColor(palette.error)
                        .fixedSize(horizontal: false, vertical: true)
                }

                HStack(spacing: 8) {
                    Spacer(minLength: 0)
                    Button(action: {
                        store.limitPopover = nil
                        store.dispatch(["op": "clearLimitError"])
                    }) {
                        Text("取消")
                            .font(.system(size: 12, weight: .medium))
                            .foregroundColor(palette.ink)
                            .padding(.horizontal, 12)
                            .frame(height: 28)
                            .background(Capsule().fill(palette.surfaceSubtle))
                            .overlay(Capsule().strokeBorder(palette.line, lineWidth: 1))
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(QuickHoverButtonStyle())

                    Button(action: { submit() }) {
                        Text(store.model.busy ? "保存中…" : "保存")
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundColor(palette.onPrimary)
                            .padding(.horizontal, 14)
                            .frame(height: 28)
                            .background(Capsule().fill(palette.accent))
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(QuickHoverButtonStyle())
                    .disabled(store.model.busy)
                }
            }
            .padding(14)
            .frame(width: 256)
            .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(palette.surface))
            .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(palette.lineStrong, lineWidth: 1))
            .shadow(color: Color.black.opacity(0.28), radius: 16, x: 0, y: 8)
        }
    }

    private func submit() {
        guard let current = store.limitPopover else { return }
        var payload: [String: Any] = [
            "op": "saveProviderLimit",
            "instanceId": current.instanceId,
            "clientId": current.clientId,
            "id": current.providerId,
            "kind": current.kind,
            "value": textValue
        ]
        if let rev = current.expectedRevision {
            payload["expectedRevision"] = rev
        }
        store.dispatch(payload)
    }
}

struct QuickQuotaDetailOverlayView: View {
    @ObservedObject var store: QuickPanelStore
    let provider: ProviderCardModel
    let palette: QuickPalette

    private var detail: QuotaDetailModel { provider.quota.detail }

    var body: some View {
        ZStack {
            Color.black.opacity(palette.isDark ? 0.38 : 0.18)
                .contentShape(Rectangle())
                .onTapGesture { store.quotaDetailProviderId = nil }

            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 8) {
                    Text("\(provider.name) 额度")
                        .font(.system(size: 13.5, weight: .semibold))
                        .foregroundColor(palette.ink)
                        .lineLimit(1)
                    Spacer(minLength: 4)
                    Button(action: { store.quotaDetailProviderId = nil }) {
                        Image(systemName: "xmark")
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundColor(palette.muted)
                            .frame(width: 24, height: 24)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(QuickHoverButtonStyle())
                    .accessibilityLabel("关闭额度详情")
                }

                ScrollView(.vertical, showsIndicators: true) {
                    VStack(alignment: .leading, spacing: 9) {
                        if let banner = detail.keyOnlyBanner {
                            Text(banner)
                                .font(.system(size: 11.5))
                                .foregroundColor(palette.muted)
                        }

                        HStack(spacing: 8) {
                            Text(detail.headline)
                                .font(.system(size: 14, weight: .semibold).monospacedDigit())
                                .foregroundColor(
                                    palette.quotaColor(
                                        provider.quota.tone,
                                        clientId: store.model.gateway?.clientId ?? ""
                                    )
                                )
                            Spacer(minLength: 4)
                            if let src = detail.sourceLabel {
                                Text(src)
                                    .font(.system(size: 11.5))
                                    .foregroundColor(palette.muted)
                            }
                            if let updated = detail.updatedTime {
                                Text(updated)
                                    .font(.system(size: 11.5).monospacedDigit())
                                    .foregroundColor(palette.muted)
                                    .help(detail.updatedTitle ?? "")
                            }
                            Button(action: {
                                var payload: [String: Any] = [
                                    "op": "refreshQuota",
                                    "id": provider.id,
                                    "instanceId": store.activeInstanceId
                                ]
                                if let cid = store.model.gateway?.clientId {
                                    payload["clientId"] = cid
                                }
                                store.dispatch(payload)
                            }) {
                                QuickRefreshIconView(
                                    loading: provider.quota.loading,
                                    color: provider.quota.hasError ? palette.error : palette.muted,
                                    fontSize: 11.5
                                )
                                .frame(width: 22, height: 22)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(QuickHoverButtonStyle())
                            .disabled(provider.quota.refreshDisabled)
                            .opacity(provider.quota.refreshDisabled ? 0.42 : 1.0)
                            .accessibilityLabel("刷新 \(provider.name) 额度")
                            .help(provider.quota.refreshTitle)
                        }

                        if let warn = detail.keyWarning {
                            Text(warn)
                                .font(.system(size: 11.5))
                                .foregroundColor(palette.warning)
                        }

                        if let err = detail.errorText {
                            Text(err)
                                .font(.system(size: 11.5))
                                .foregroundColor(palette.error)
                                .fixedSize(horizontal: false, vertical: true)
                        }

                        ForEach(detail.subscriptions) { sub in
                            VStack(alignment: .leading, spacing: 5) {
                                HStack(spacing: 6) {
                                    Text(sub.title)
                                        .font(.system(size: 12, weight: .semibold))
                                        .foregroundColor(palette.ink)
                                    if let badge = sub.statusBadge {
                                        Text(badge)
                                            .font(.system(size: 11))
                                            .foregroundColor(palette.warning)
                                    }
                                    Spacer(minLength: 4)
                                    if let exp = sub.expiresText {
                                        Text(exp)
                                            .font(.system(size: 11).monospacedDigit())
                                            .foregroundColor(palette.muted)
                                    }
                                }
                                planTable(label: "周期", unit: sub.unitBadge, rows: sub.plans)
                            }
                            .padding(8)
                            .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(palette.surfaceSubtle))
                        }

                        if !detail.standalonePlans.isEmpty {
                            VStack(alignment: .leading, spacing: 5) {
                                planTable(label: "额度", unit: detail.standaloneUnit, rows: detail.standalonePlans)
                            }
                            .padding(8)
                            .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(palette.surfaceSubtle))
                        }

                        if let exp = detail.expiryText {
                            Text(exp)
                                .font(.system(size: 11.5).monospacedDigit())
                                .foregroundColor(palette.muted)
                        }

                        if !detail.usageRows.isEmpty {
                            VStack(alignment: .leading, spacing: 6) {
                                Button(action: { store.quotaUsageExpanded.toggle() }) {
                                    HStack(spacing: 5) {
                                        Image(systemName: store.quotaUsageExpanded ? "chevron.down" : "chevron.right")
                                            .font(.system(size: 10, weight: .semibold))
                                        Text("用量统计")
                                            .font(.system(size: 12, weight: .medium))
                                        Spacer(minLength: 0)
                                    }
                                    .foregroundColor(palette.muted)
                                    .padding(.vertical, 3)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .contentShape(Rectangle())
                                }
                                .buttonStyle(QuickHoverButtonStyle())

                                if store.quotaUsageExpanded {
                                    VStack(spacing: 4) {
                                        HStack {
                                            Text("时间").frame(width: 44, alignment: .leading)
                                            Text("请求").frame(maxWidth: .infinity, alignment: .trailing)
                                            Text("Token").frame(maxWidth: .infinity, alignment: .trailing)
                                            Text("费用").frame(maxWidth: .infinity, alignment: .trailing)
                                        }
                                        .font(.system(size: 11, weight: .medium))
                                        .foregroundColor(palette.muted)

                                        ForEach(detail.usageRows) { row in
                                            HStack {
                                                Text(row.label)
                                                    .foregroundColor(palette.muted)
                                                    .frame(width: 44, alignment: .leading)
                                                Text(row.requests)
                                                    .frame(maxWidth: .infinity, alignment: .trailing)
                                                Text(row.tokens)
                                                    .frame(maxWidth: .infinity, alignment: .trailing)
                                                Text(row.cost)
                                                    .frame(maxWidth: .infinity, alignment: .trailing)
                                            }
                                            .font(.system(size: 11.5).monospacedDigit())
                                            .foregroundColor(palette.ink)
                                        }
                                    }
                                    .padding(8)
                                    .background(RoundedRectangle(cornerRadius: 9, style: .continuous).fill(palette.surfaceSubtle))
                                }
                            }
                        }
                    }
                }
                .frame(maxHeight: 360)
            }
            .padding(14)
            .frame(width: 372)
            .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(palette.surface))
            .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(palette.lineStrong, lineWidth: 1))
            .shadow(color: Color.black.opacity(0.32), radius: 18, x: 0, y: 8)
        }
    }

    private func planTable(label: String, unit: String?, rows: [QuotaPlanRowModel]) -> some View {
        VStack(spacing: 4) {
            HStack {
                Text(unit != nil ? "\(label) (\(unit!))" : label)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Text("剩余")
                    .frame(width: 82, alignment: .trailing)
                Text("已用 / 上限")
                    .frame(width: 112, alignment: .trailing)
            }
            .font(.system(size: 11, weight: .medium))
            .foregroundColor(palette.muted)

            ForEach(rows) { row in
                HStack(alignment: .top) {
                    VStack(alignment: .leading, spacing: 1) {
                        Text(row.name)
                            .font(.system(size: 11.5, weight: .medium))
                            .foregroundColor(palette.ink)
                        if let reset = row.resetText {
                            Text(reset)
                                .font(.system(size: 10.5).monospacedDigit())
                                .foregroundColor(palette.muted)
                                .help(row.resetTitle ?? reset)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)

                    Text(row.remainingText)
                        .font(.system(size: 11.5, weight: .medium).monospacedDigit())
                        .foregroundColor(palette.ink)
                        .frame(width: 82, alignment: .trailing)

                    Text("\(row.usedText) / \(row.totalText)")
                        .font(.system(size: 11.5).monospacedDigit())
                        .foregroundColor(palette.muted)
                        .frame(width: 112, alignment: .trailing)
                }
            }
        }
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
    let deep: Color
    let fill: Color
    let inner: Color
    let line: Color
    let bright: Color
    let glow: Color
    let thaw: Color
    let violet = Color(.sRGB, red: 167 / 255, green: 139 / 255, blue: 250 / 255, opacity: 0.20)

    init(isDark: Bool) {
        func c(_ r: Double, _ g: Double, _ b: Double, _ a: Double) -> Color {
            Color(.sRGB, red: r / 255, green: g / 255, blue: b / 255, opacity: a)
        }
        if isDark {
            deep = c(37, 99, 235, 0.18)
            fill = c(114, 209, 250, 0.20)
            inner = c(196, 243, 255, 0.30)
            line = c(154, 228, 255, 0.78)
            bright = c(236, 254, 255, 0.95)
            glow = c(56, 189, 248, 0.30)
            thaw = c(52, 211, 153, 0.24)
        } else {
            deep = c(56, 189, 248, 0.14)
            fill = c(148, 224, 252, 0.24)
            inner = c(224, 248, 255, 0.50)
            line = c(56, 189, 248, 0.74)
            bright = c(240, 253, 255, 0.94)
            glow = c(125, 211, 252, 0.32)
            thaw = c(52, 211, 153, 0.26)
        }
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
                .fill(colors.deep)
                .overlay(IceGlyph.deep.stroke(colors.line.opacity(0.55), lineWidth: 0.5))
                .scaleEffect(1 + 0.05 * drift, anchor: .topLeading)
            IceGlyph.facet
                .fill(colors.fill)
                .overlay(IceGlyph.facet.stroke(colors.line, lineWidth: 0.6))
                .scaleEffect(1 + 0.03 * drift, anchor: .topLeading)
            IceGlyph.inner
                .fill(
                    LinearGradient(
                        colors: [colors.inner, colors.fill],
                        startPoint: .topLeading,
                        endPoint: .bottomTrailing
                    )
                )
                .overlay(IceGlyph.inner.stroke(colors.bright.opacity(0.8), lineWidth: 0.5))
            IceGlyph.vein
                .trim(from: 0, to: vein)
                .stroke(colors.line, style: StrokeStyle(lineWidth: 0.7, lineCap: .round))
            IceGlyph.shardA
                .fill(colors.inner)
                .overlay(IceGlyph.shardA.stroke(colors.line, lineWidth: 0.4))
                .offset(x: 9 * drift, y: 13 * drift)
                .opacity(Double(1 - drift))
            IceGlyph.shardB
                .fill(colors.inner)
                .overlay(IceGlyph.shardB.stroke(colors.line, lineWidth: 0.4))
                .offset(x: 14 * drift, y: 8 * drift)
                .opacity(Double(1 - drift))
            IceGlyph.glint
                .fill(colors.bright)
                .opacity(0.72 * Double(vein))
        }
        .frame(width: 96, height: 96)
        .scaleEffect(0.62 + 0.38 * grown, anchor: .topLeading)
        .opacity(Double(grown))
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
    @State private var sweep: CGFloat = 1
    @State private var pulse: CGFloat = 1
    @State private var running = false
    @State private var run = 0

    private static let corners: [(Alignment, Double)] = [
        (.topLeading, 0), (.topTrailing, 90), (.bottomTrailing, 180), (.bottomLeading, 270),
    ]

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
                if running {
                    Circle()
                        .stroke(active ? colors.glow : colors.thaw, lineWidth: 30)
                        .blur(radius: 12)
                        .scaleEffect(0.35 + 1.5 * pulse)
                        .opacity(Double(1 - pulse))
                        .animation(.easeOut(duration: active ? 1.12 : 0.76), value: pulse)
                }
                RoundedRectangle(cornerRadius: 22, style: .continuous)
                    .strokeBorder(colors.glow, lineWidth: 7)
                    .blur(radius: 6)
                    .opacity(Double(grown))
                    .animation(ease(1.42), value: grown)
                RoundedRectangle(cornerRadius: 22, style: .continuous)
                    .strokeBorder(colors.line, lineWidth: 1.5)
                    .opacity(Double(grown))
                    .animation(ease(1.42), value: grown)
                ForEach(0..<2, id: \.self) { index in
                    IceRime()
                        .fill(colors.inner)
                        .frame(height: 10)
                        .padding(.horizontal, 96)
                        .scaleEffect(x: 1, y: grown, anchor: .top)
                        .opacity(0.82 * Double(grown))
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
                        .rotationEffect(.degrees(Self.corners[index].1))
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: Self.corners[index].0)
                }
                if running {
                    GeometryReader { proxy in
                        Rectangle()
                            .fill(
                                LinearGradient(
                                    stops: [
                                        .init(color: .clear, location: 0.34),
                                        .init(color: colors.glow, location: 0.45),
                                        .init(color: colors.bright.opacity(0.55), location: 0.50),
                                        .init(color: active ? colors.violet : colors.thaw, location: 0.55),
                                        .init(color: .clear, location: 0.66),
                                    ],
                                    startPoint: UnitPoint(x: 0, y: 0.3),
                                    endPoint: UnitPoint(x: 1, y: 0.7)
                                )
                            )
                            .offset(x: (sweep * 2 - 1) * proxy.size.width * 0.72)
                            .animation(
                                .timingCurve(0.22, 1, 0.36, 1, duration: active ? 1.32 : 0.76)
                                    .delay(active ? 0.06 : 0),
                                value: sweep
                            )
                    }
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
            sweep = 1
            pulse = 1
        }
    }

    private func play(_ on: Bool) {
        run += 1
        let current = run
        still {
            running = true
            sweep = 0
            pulse = 0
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
            sweep = 1
            pulse = 1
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

// MARK: - Root SwiftUI View

struct QuickPanelRootView: View {
    @ObservedObject var store: QuickPanelStore
    @Environment(\.colorScheme) private var systemColorScheme

    private var palette: QuickPalette {
        let isDark: Bool
        switch store.model.appearanceMode {
        case "dark":
            isDark = true
        case "light":
            isDark = false
        default:
            isDark = (systemColorScheme == .dark)
        }
        return QuickPalette(isDark: isDark)
    }

    var body: some View {
        ZStack {
            VisualEffectSurface(isDark: palette.isDark)
            palette.canvas.opacity(palette.isDark ? 0.88 : 0.90)

            VStack(spacing: 8) {
                QuickFreezeCardView(
                    freeze: store.model.freeze,
                    palette: palette,
                    onToggle: {
                        store.dispatch([
                            "op": "toggleFreeze",
                            "instanceId": store.activeInstanceId
                        ])
                    }
                )

                if !store.model.instances.isEmpty {
                    QuickInstanceRowView(
                        instances: store.model.instances,
                        status: store.model.instanceStatus,
                        retry: store.model.instanceRetry,
                        busy: store.model.busy,
                        palette: palette,
                        onSelect: { id in store.dispatch(["op": "selectInstance", "id": id]) }
                    )
                }

                if let speed = store.model.speed {
                    QuickSpeedCardView(speed: speed, palette: palette)
                }

                QuickToolbarView(
                    clients: store.model.clients,
                    pinned: store.model.pinned,
                    busy: store.model.busy,
                    palette: palette,
                    onSelectClient: { cid in store.dispatch(["op": "selectClient", "clientId": cid]) },
                    onTogglePin: { store.dispatch(["op": "togglePinned"]) },
                    onClose: { store.dispatch(["op": "closePanel"]) }
                )

                ScrollView(.vertical, showsIndicators: true) {
                    VStack(alignment: .leading, spacing: 8) {
                        if store.decodeFailed {
                            Text("面板数据格式不符，显示的是上一次的内容")
                                .font(.system(size: 12))
                                .foregroundColor(palette.error)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(.horizontal, 12)
                                .padding(.vertical, 9)
                                .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(palette.errorSoft))
                                .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(palette.error.opacity(0.32), lineWidth: 1))
                        }

                        if let err = store.model.errorBanner, !err.isEmpty {
                            Text(err)
                                .font(.system(size: 12))
                                .foregroundColor(palette.error)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(.horizontal, 12)
                                .padding(.vertical, 9)
                                .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(palette.errorSoft))
                                .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(palette.error.opacity(0.32), lineWidth: 1))
                        }

                        if let notice = store.model.noticeBanner, !notice.isEmpty {
                            Text(notice)
                                .font(.system(size: 12))
                                .foregroundColor(palette.ink)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(.horizontal, 12)
                                .padding(.vertical, 9)
                                .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(palette.accentSoft))
                                .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(palette.accent.opacity(0.28), lineWidth: 1))
                        }

                        if !store.model.clientVisible {
                            emptyCard(
                                title: "未显示平台",
                                buttonTitle: "设置平台",
                                action: { store.dispatch(["op": "openMain", "page": "settings"]) }
                            )
                        } else if let gateway = store.model.gateway {
                            QuickGatewayBarView(
                                gateway: gateway,
                                busy: store.model.busy,
                                palette: palette,
                                onToggleMode: {
                                    store.dispatch([
                                        "op": "toggleGatewayMode",
                                        "instanceId": store.activeInstanceId,
                                        "clientId": gateway.clientId
                                    ])
                                },
                                onTogglePower: {
                                    store.dispatch([
                                        "op": "toggleGatewayPower",
                                        "instanceId": store.activeInstanceId,
                                        "clientId": gateway.clientId
                                    ])
                                }
                            )

                            if let badge = gateway.waitingBadge {
                                Text(badge)
                                    .font(.system(size: 12, weight: .semibold).monospacedDigit())
                                    .foregroundColor(palette.warning)
                                    .padding(.horizontal, 12)
                                    .padding(.vertical, 5)
                                    .background(Capsule().fill(palette.warningSoft))
                                    .overlay(Capsule().strokeBorder(palette.warning.opacity(0.32), lineWidth: 1))
                            }

                            if !gateway.longWaits.isEmpty {
                                QuickLongWaitsView(
                                    waits: gateway.longWaits,
                                    palette: palette,
                                    onCancel: { reqId in
                                        store.dispatch([
                                            "op": "cancelWait",
                                            "requestId": reqId,
                                            "instanceId": store.activeInstanceId,
                                            "clientId": gateway.clientId
                                        ])
                                    }
                                )
                            }

                            if gateway.providers.isEmpty {
                                emptyCard(
                                    title: "尚无供应商",
                                    buttonTitle: "添加供应商",
                                    action: { store.dispatch(["op": "openMain", "page": "gateway"]) }
                                )
                            } else {
                                providerList(gateway: gateway)
                            }
                        } else {
                            Text("正在读取供应商…")
                                .font(.system(size: 12.5))
                                .foregroundColor(palette.muted)
                                .frame(maxWidth: .infinity)
                                .padding(.vertical, 28)
                                .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(palette.surface))
                        }
                    }
                    .padding(.horizontal, 1)
                }

                // Sleep and the client apps are this machine's, not a server's.
                if !store.model.remote {
                    QuickControlsDockView(
                        controls: store.model.controls,
                        palette: palette,
                        dispatch: { store.dispatch($0) }
                    )
                }

                HStack {
                    Button(action: { store.dispatch(["op": "openMain"]) }) {
                        HStack(spacing: 4) {
                            Text("打开 Vela")
                            Image(systemName: "arrow.up.right")
                                .font(.system(size: 10, weight: .semibold))
                        }
                        .font(.system(size: 11.5, weight: .medium))
                        .foregroundColor(palette.muted)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 4)
                        .frame(minHeight: 28)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(QuickHoverButtonStyle())

                    Spacer()

                    Button(action: { store.dispatch(["op": "openMain", "page": "gateway"]) }) {
                        Text("管理供应商")
                            .font(.system(size: 11.5, weight: .medium))
                            .foregroundColor(palette.muted)
                            .padding(.horizontal, 10)
                            .padding(.vertical, 4)
                            .frame(minHeight: 28)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(QuickHoverButtonStyle())
                }
                .frame(minHeight: 28)
            }
            .padding(10)

            QuickIceOverlayView(active: store.model.freeze.tone == "ice", isDark: palette.isDark)

            if let limitDraft = store.limitPopover {
                QuickLimitOverlayView(store: store, draft: limitDraft, palette: palette)
                    .id("\(limitDraft.instanceId):\(limitDraft.clientId):\(limitDraft.providerId):\(limitDraft.kind)")
            } else if let qid = store.quotaDetailProviderId,
                      let provider = store.model.gateway?.providers.first(where: { $0.id == qid }) {
                QuickQuotaDetailOverlayView(store: store, provider: provider, palette: palette)
            }
        }
        .clipShape(RoundedRectangle(cornerRadius: 22, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 22, style: .continuous)
                .strokeBorder(palette.lineStrong, lineWidth: 1)
        )
        .environment(\.colorScheme, palette.isDark ? .dark : .light)
        .environment(\.quickPanelVisible, store.isVisible)
    }

    private func emptyCard(title: String, buttonTitle: String, action: @escaping () -> Void) -> some View {
        VStack(spacing: 10) {
            Text(title)
                .font(.system(size: 13))
                .foregroundColor(palette.muted)
            Button(action: action) {
                Text(buttonTitle)
                    .font(.system(size: 12, weight: .medium))
                    .foregroundColor(palette.accent)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 5)
                    .background(Capsule().fill(palette.accentSoft))
                    .overlay(Capsule().strokeBorder(palette.accent.opacity(0.32), lineWidth: 1))
                    .contentShape(Rectangle())
            }
            .buttonStyle(QuickHoverButtonStyle())
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 28)
        .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(palette.surface))
        .overlay(
            RoundedRectangle(cornerRadius: 16, style: .continuous)
                .strokeBorder(style: StrokeStyle(lineWidth: 1, dash: [5, 4]))
                .foregroundColor(palette.lineStrong)
        )
    }

    private func providerList(gateway: GatewayCardModel) -> some View {
        let orderedProviders: [ProviderCardModel] = {
            guard let drag = store.activeDrag else { return gateway.providers }
            let map = Dictionary(uniqueKeysWithValues: gateway.providers.map { ($0.id, $0) })
            return drag.currentIds.compactMap { map[$0] }
        }()
        let rowSpacing: CGFloat = 7.0
        // Rows differ in height, so the target comes from each measured row.
        let stride: (String) -> CGFloat = { id in (store.rowHeights[id] ?? 71.0) + rowSpacing }

        return VStack(spacing: rowSpacing) {
            ForEach(orderedProviders) { provider in
                QuickProviderRowView(
                    store: store,
                    provider: provider,
                    gatewayRevision: gateway.revision,
                    clientId: gateway.clientId,
                    rowDisabled: store.model.busy || (store.activeDrag != nil && store.activeDrag?.id != provider.id),
                    isDragging: store.activeDrag?.id == provider.id,
                    palette: palette,
                    onDragChanged: { translationY in
                        let ids = gateway.providers.map { $0.id }
                        guard let startIdx = ids.firstIndex(of: provider.id) else { return }
                        if store.activeDrag == nil {
                            store.activeDrag = DragSession(
                                instanceId: store.activeInstanceId,
                                clientId: gateway.clientId,
                                id: provider.id,
                                initialIds: ids,
                                expectedRevision: gateway.revision,
                                currentIds: ids
                            )
                        }
                        var targetIdx = startIdx
                        var passed: CGFloat = 0
                        let neighbours = translationY >= 0
                            ? Array(ids[(startIdx + 1)...])
                            : Array(ids[..<startIdx].reversed())
                        for id in neighbours {
                            let step = stride(id)
                            guard abs(translationY) > passed + step / 2 else { break }
                            passed += step
                            targetIdx += translationY >= 0 ? 1 : -1
                        }
                        var reordered = ids
                        let item = reordered.remove(at: startIdx)
                        reordered.insert(item, at: targetIdx)
                        if store.activeDrag?.currentIds != reordered {
                            store.activeDrag?.currentIds = reordered
                        }
                    },
                    onDragEnded: {
                        guard let drag = store.activeDrag else { return }
                        store.activeDrag = nil
                        if drag.currentIds != drag.initialIds {
                            store.dispatch([
                                "op": "reorderProviders",
                                "instanceId": drag.instanceId,
                                "clientId": drag.clientId,
                                "ids": drag.currentIds,
                                "expectedRevision": drag.expectedRevision
                            ])
                        }
                    },
                    onMoveByStep: { step in
                        var ids = gateway.providers.map { $0.id }
                        guard let idx = ids.firstIndex(of: provider.id) else { return }
                        let next = max(0, min(ids.count - 1, idx + step))
                        guard next != idx else { return }
                        let item = ids.remove(at: idx)
                        ids.insert(item, at: next)
                        store.dispatch([
                            "op": "reorderProviders",
                            "instanceId": store.activeInstanceId,
                            "clientId": gateway.clientId,
                            "ids": ids,
                            "expectedRevision": gateway.revision
                        ])
                    }
                )
                .background(
                    GeometryReader { geo in
                        Color.clear.preference(
                            key: ProviderRowHeightKey.self,
                            value: [provider.id: geo.size.height]
                        )
                    }
                )
            }
        }
        .coordinateSpace(name: "providerList")
        .onPreferenceChange(ProviderRowHeightKey.self) { store.rowHeights = $0 }
    }
}

// MARK: - AppKit NSPanel & Controller

final class VelaQuickPanel: NSPanel {
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }
}

final class QuickPanelController: NSObject {
    static let shared = QuickPanelController()

    private let store = QuickPanelStore()
    private var panel: VelaQuickPanel?
    private weak var statusItem: NSStatusItem?
    private var lastAnchorScreenRect: NSRect?
    private var callback: (@convention(c) (UnsafePointer<CChar>?) -> Void)?
    private var globalMouseMonitor: Any?
    private var localKeyMonitor: Any?
    private var resignObserver: NSObjectProtocol?
    private var menuTrackingDepth: Int = 0

    private override init() {
        super.init()
        store.sendAction = { [weak self] payload in
            self?.emitToRust(payload)
        }
    }

    func setCallback(_ cb: @escaping @convention(c) (UnsafePointer<CChar>?) -> Void) {
        callback = cb
    }

    func attachStatusItem(_ raw: UnsafeRawPointer?) {
        guard let raw = raw else { return }
        statusItem = Unmanaged<NSStatusItem>.fromOpaque(raw).takeUnretainedValue()
    }

    var isVisible: Bool {
        panel?.isVisible ?? false
    }

    func beginMenuTracking() {
        menuTrackingDepth += 1
    }

    func endMenuTracking() {
        menuTrackingDepth = max(0, menuTrackingDepth - 1)
        if menuTrackingDepth == 0, let p = panel, p.isVisible {
            p.makeKey()
        }
    }

    private var isTrackingPopupOrChild: Bool {
        if menuTrackingDepth > 0 { return true }
        if RunLoop.current.currentMode == .eventTracking { return true }
        if let p = panel {
            if !(p.childWindows ?? []).isEmpty { return true }
            if NSApp.keyWindow?.parent === p { return true }
        }
        return false
    }

    func updateJson(_ jsonPtr: UnsafePointer<CChar>?) {
        guard let jsonPtr = jsonPtr else { return }
        let data = Data(bytes: jsonPtr, count: strlen(jsonPtr))
        if let decoded = try? JSONDecoder().decode(QuickPanelViewModel.self, from: data) {
            store.decodeFailed = false
            store.apply(decoded)
            applyPanelAppearance(decoded.appearanceMode)
        } else {
            // Keep the last good view and say why it stopped updating.
            store.decodeFailed = true
        }
    }

    func toggle(jsonPtr: UnsafePointer<CChar>?) -> Bool {
        if let panel = panel, panel.isVisible {
            hide(notifyRust: true)
            return false
        }
        updateJson(jsonPtr)
        show()
        return true
    }

    func show() {
        let p = ensurePanel()
        applyPanelAppearance(store.model.appearanceMode)
        positionPanel(p)
        store.isVisible = true
        installMonitors()
        p.orderFrontRegardless()
        p.makeKey()
    }

    func hide(notifyRust: Bool) {
        removeMonitors()
        menuTrackingDepth = 0
        store.isVisible = false
        store.resetTransient()
        panel?.orderOut(nil)
        if notifyRust {
            emitToRust(["op": "panelVisibility", "visible": false])
        }
    }

    private func ensurePanel() -> VelaQuickPanel {
        if let existing = panel {
            return existing
        }
        let style: NSWindow.StyleMask = [.borderless, .nonactivatingPanel, .fullSizeContentView]
        let p = VelaQuickPanel(
            contentRect: NSRect(x: 0, y: 0, width: 420, height: 720),
            styleMask: style,
            backing: .buffered,
            defer: false
        )
        p.title = "Vela 快捷面板"
        p.isFloatingPanel = true
        p.level = .popUpMenu
        p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient]
        p.hidesOnDeactivate = false
        p.isOpaque = false
        p.backgroundColor = .clear
        p.hasShadow = true
        p.isMovable = false

        let hosting = NSHostingView(rootView: QuickPanelRootView(store: store))
        hosting.frame = NSRect(x: 0, y: 0, width: 420, height: 720)
        hosting.autoresizingMask = [.width, .height]
        p.contentView = hosting

        resignObserver = NotificationCenter.default.addObserver(
            forName: NSWindow.didResignKeyNotification,
            object: p,
            queue: .main
        ) { [weak self] _ in
            self?.handleDidResignKey()
        }

        panel = p
        return p
    }

    private func applyPanelAppearance(_ mode: String) {
        guard let panel = panel else { return }
        switch mode {
        case "dark":
            panel.appearance = NSAppearance(named: .darkAqua)
        case "light":
            panel.appearance = NSAppearance(named: .aqua)
        default:
            panel.appearance = nil
        }
    }

    private func currentTrayScreenRect() -> NSRect? {
        if let button = statusItem?.button, let win = button.window {
            let inWin = button.convert(button.bounds, to: nil)
            let rect = win.convertToScreen(inWin)
            lastAnchorScreenRect = rect
            return rect
        }
        return lastAnchorScreenRect
    }

    private func isMouseInsideTrayButton() -> Bool {
        guard let rect = currentTrayScreenRect() else { return false }
        return rect.insetBy(dx: -3, dy: -3).contains(NSEvent.mouseLocation)
    }

    private func positionPanel(_ p: NSPanel) {
        let trayRect = currentTrayScreenRect()
        let mouse = NSEvent.mouseLocation
        let anchorPoint = trayRect.map { CGPoint(x: $0.midX, y: $0.minY) } ?? mouse

        let screen = statusItem?.button?.window?.screen
            ?? NSScreen.screens.first(where: { $0.frame.contains(anchorPoint) })
            ?? NSScreen.main
            ?? NSScreen.screens.first

        let visible = screen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let width = min(420.0, visible.width)
        let height = min(720.0, visible.height)

        let rawX = anchorPoint.x - width / 2.0
        let x = min(max(rawX, visible.minX), visible.maxX - width)

        let rawY: CGFloat
        if let tray = trayRect {
            if tray.minY >= visible.midY {
                rawY = tray.minY - height - 4.0
            } else {
                rawY = tray.maxY + 4.0
            }
        } else {
            rawY = visible.maxY - height - 4.0
        }
        let y = min(max(rawY, visible.minY), visible.maxY - height)
        p.setFrame(NSRect(x: x, y: y, width: width, height: height), display: true)
    }

    private func handleDidResignKey() {
        guard let p = panel, p.isVisible, !store.model.pinned else { return }
        if isTrackingPopupOrChild { return }
        if isMouseInsideTrayButton() { return }
        hide(notifyRust: true)
    }

    private func installMonitors() {
        removeMonitors()
        globalMouseMonitor = NSEvent.addGlobalMonitorForEvents(
            matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown]
        ) { [weak self] _ in
            guard let self = self,
                  let p = self.panel,
                  p.isVisible,
                  !self.store.model.pinned else { return }
            if self.isTrackingPopupOrChild { return }
            let mouse = NSEvent.mouseLocation
            if p.frame.contains(mouse)
                || (p.childWindows ?? []).contains(where: { $0.isVisible && $0.frame.contains(mouse) })
                || self.isMouseInsideTrayButton() {
                return
            }
            self.hide(notifyRust: true)
        }

        localKeyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            guard let self = self,
                  let p = self.panel,
                  p.isVisible,
                  p.isKeyWindow else { return event }
            if event.keyCode == 53 { // Escape
                if let textView = p.firstResponder as? NSTextView, textView.hasMarkedText() {
                    return event
                }
                if !self.store.handleEscape() {
                    self.hide(notifyRust: true)
                }
                return nil
            }
            return event
        }
    }

    private func removeMonitors() {
        if let monitor = globalMouseMonitor {
            NSEvent.removeMonitor(monitor)
            globalMouseMonitor = nil
        }
        if let monitor = localKeyMonitor {
            NSEvent.removeMonitor(monitor)
            localKeyMonitor = nil
        }
    }

    private func emitToRust(_ payload: [String: Any]) {
        guard let cb = callback,
              let data = try? JSONSerialization.data(withJSONObject: payload, options: []),
              let json = String(data: data, encoding: .utf8) else { return }
        json.withCString { ptr in
            cb(ptr)
        }
    }
}

// MARK: - C FFI Entrypoints

@_cdecl("vela_macos_effective_dark")
public func vela_macos_effective_dark() -> Bool {
    if Thread.isMainThread, let app = NSApp {
        return app.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
    }
    return UserDefaults.standard.string(forKey: "AppleInterfaceStyle") == "Dark"
}

@_cdecl("vela_quick_init")
public func vela_quick_init(_ callback: @escaping @convention(c) (UnsafePointer<CChar>?) -> Void) {
    dispatchPrecondition(condition: .onQueue(.main))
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
