import AppKit
import QuickVaultCore
import SwiftUI
import XCTest
@testable import QuickVault

/// Plan 6 Task 10: PNG images of the panel and the windows in light and dark mode, for the
/// visual check. The data is fake (FakeVault): no vault, no keychain, no disk store. The
/// test runs only when `QV_SNAPSHOT_DIR` is set (pass `TEST_RUNNER_QV_SNAPSHOT_DIR=<dir>`
/// to `xcodebuild test`). Otherwise it is skipped.
@MainActor
final class SnapshotTests: XCTestCase {
    private var directory: URL!

    override func setUp() async throws {
        guard let path = ProcessInfo.processInfo.environment["QV_SNAPSHOT_DIR"], !path.isEmpty else {
            throw XCTSkip("Set QV_SNAPSHOT_DIR to write the snapshots.")
        }
        directory = URL(fileURLWithPath: path)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    }

    // MARK: Fake data

    private static let safari = FillTarget(
        pid: 99, bundleId: "com.apple.Safari", appName: "Safari", browser: .safari)

    private static func row(
        _ id: String, _ name: String, _ subtitle: String?, kind: ItemKind = .login, totp: Bool = false,
        account: String = "a1"
    ) -> ItemRow {
        ItemRow(
            item: ItemRef(accountId: account, cipherId: id), accountLabel: "alex@example.com",
            kind: kind, name: name, subtitle: subtitle, firstHost: nil, favorite: false,
            reprompt: false, hasTotp: totp, contextMatch: false)
    }

    private static let rows: [ItemRow] = [
        row("github", "GitHub", "alex@example.com", totp: true),
        row("gitlab", "GitLab", "alex.work@example.com"),
        row("notes", "Git deploy notes", nil, kind: .secureNote),
        row("visa", "Visa Platinum", "•••• 4242", kind: .card),
        row("passport", "Passport", "Alex Example", kind: .identity),
        row("ssh", "Build server key", "ed25519", kind: .sshKey),
    ]

    private func makeVault(unlocked: Bool = true, accounts: Int = 1) -> FakeVault {
        let list = (0..<accounts).map { index in
            FakeVault.account("a\(index + 1)", email: index == 0 ? "alex@example.com" : "alex.work@example.com",
                              unlocked: unlocked)
        }
        let vault = FakeVault(accounts: list)
        vault.rows = Self.rows
        for row in Self.rows {
            let fields: [FieldView] = switch row.kind {
            case .login:
                [
                    FieldView(field: .username, label: "Username", sensitivity: .plain, copyable: true),
                    FieldView(field: .password, label: "Password", sensitivity: .password, copyable: true),
                    FieldView(field: .uri(index: 0), label: "Website", sensitivity: .plain, copyable: true),
                ]
            case .card:
                [FieldView(field: .cardNumber, label: "Number", sensitivity: .secret, copyable: true)]
            default:
                [FieldView(field: .notes, label: "Notes", sensitivity: .secret, copyable: true)]
            }
            vault.details[row.item] = ItemDetail(
                row: row,
                uris: row.kind == .login ? [UriView(index: 0, uri: "https://github.com", host: "github.com")] : [],
                fields: fields, viewPassword: true)
            vault.fieldValues[row.item] = [.username: row.subtitle ?? "", .uri(index: 0): "https://github.com"]
        }
        vault.totpCodes[Self.rows[0].item] = TotpCode(code: "482913", secondsLeft: 21)
        return vault
    }

    private func makePanel(
        _ vault: FakeVault, dark: Bool, unlockScreen: Bool = false, target: FillTarget? = nil
    ) -> PanelController {
        let state = AppState(vault: vault, settings: Settings())
        state.refreshAccounts()
        let reader = FakeContextReader()
        reader.target = target
        let controller = PanelController(appState: state, contextReader: reader)
        if unlockScreen {
            let touchID = FakeTouchID()
            controller.content.makeUnlockModel = { UnlockModel(appState: state, touchID: touchID, account: $0) }
        }
        controller.panel.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        return controller
    }

    // MARK: Capture

    private func settle() {
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
    }

    private func capture(_ view: NSView, _ name: String) throws {
        settle()
        view.layoutSubtreeIfNeeded()
        let rep = try XCTUnwrap(view.bitmapImageRepForCachingDisplay(in: view.bounds))
        view.cacheDisplay(in: view.bounds, to: rep)
        let data = try XCTUnwrap(rep.representation(using: .png, properties: [:]))
        try data.write(to: directory.appendingPathComponent("\(name).png"))
    }

    private func capturePanel(_ controller: PanelController, _ name: String) throws {
        controller.contentHeightDidChange(controller.content.preferredHeight)
        try capture(try XCTUnwrap(controller.panel.contentView), name)
    }

    private func captureWindow<V: View>(_ view: V, _ name: String, dark: Bool) throws {
        let host = NSHostingView(rootView: view)
        let window = NSWindow(
            contentRect: NSRect(origin: .zero, size: host.fittingSize), styleMask: [.borderless],
            backing: .buffered, defer: false)
        window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        window.contentView = host
        window.setContentSize(host.fittingSize)
        window.orderFront(nil)
        defer { window.orderOut(nil) }
        try capture(host, name)
    }

    // MARK: Snapshots

    func testPanelStates() throws {
        for dark in [false, true] {
            let mode = dark ? "dark" : "light"

            let empty = makePanel(makeVault(), dark: dark)
            empty.show()
            try capturePanel(empty, "01-panel-empty-\(mode)")

            empty.hide()
            let vault = makeVault()
            vault.contextMatches = ["github", "gitlab"]
            let suggest = makePanel(vault, dark: dark, target: Self.safari)
            suggest.show()
            try capturePanel(suggest, "02-panel-suggestions-\(mode)")
            suggest.hide()

            let results = makePanel(makeVault(), dark: dark)
            results.show()
            results.content.query = "git"
            try capturePanel(results, "03-panel-results-\(mode)")

            results.content.openDetail()
            try capturePanel(results, "04-panel-detail-\(mode)")
            results.content.closeDetail()

            results.content.showActions()
            try capturePanel(results, "05-panel-actions-\(mode)")
            results.content.closeOverlay()

            results.content.showShortcuts()
            try capturePanel(results, "06-panel-shortcuts-\(mode)")
            results.content.closeOverlay()

            results.content.query = "gitub"
            let none = makeVault()
            none.rows = []
            let noResults = makePanel(none, dark: dark)
            noResults.show()
            noResults.content.query = "gitub"
            try capturePanel(noResults, "07-panel-no-results-\(mode)")
            noResults.hide()
            results.hide()

            let locked = makePanel(makeVault(unlocked: false), dark: dark, unlockScreen: true)
            locked.show()
            try capturePanel(locked, "08-panel-locked-\(mode)")
            locked.hide()

            let noAccount = makePanel(FakeVault(accounts: []), dark: dark)
            noAccount.show()
            try capturePanel(noAccount, "09-panel-no-account-\(mode)")
            noAccount.hide()

            let longVault = makeVault(accounts: 2)
            longVault.rows.insert(
                Self.row("long", "A very long item name that does not fit on one line of the panel",
                         "a.very.long.username.for.testing@subdomain.example.com"), at: 0)
            longVault.details[longVault.rows[0].item] = ItemDetail(
                row: longVault.rows[0], uris: [], fields: [], viewPassword: true)
            let long = makePanel(longVault, dark: dark)
            long.show()
            long.content.query = "a"
            try capturePanel(long, "10-panel-long-names-\(mode)")
            long.hide()
        }
    }

    func testWindows() throws {
        for dark in [false, true] {
            let mode = dark ? "dark" : "light"
            let vault = makeVault(unlocked: false)
            let state = AppState(vault: vault, settings: Settings())
            state.refreshAccounts()

            let login = LoginModel(appState: state, openURL: { _ in })
            try captureWindow(LoginView(model: login), "11-login-server-\(mode)", dark: dark)
            login.serverOption = .us
            login.continueFromServer()
            try captureWindow(LoginView(model: login), "12-login-credentials-\(mode)", dark: dark)

            let unlock = UnlockModel(appState: state, touchID: FakeTouchID(), account: nil)
            try captureWindow(UnlockView(model: unlock), "13-unlock-window-\(mode)", dark: dark)

            let settings = SettingsModel(
                appState: state, touchID: FakeTouchIDEntries(), loginItem: FakeLoginItem(),
                biometryAvailable: { true }, save: { _ in }, confirmRemove: { _, _ in false },
                notificationCenter: NotificationCenter())
            for tab in SettingsTab.allCases {
                try captureWindow(
                    SettingsView(model: settings, tab: tab), "14-settings-\(tab)-\(mode)", dark: dark)
            }
        }
    }

    func testLargeType() throws {
        let window = LargeTypeWindow(value: "aB3$-x9Q0")
        window.orderFront(nil)
        defer { window.orderOut(nil) }
        try capture(try XCTUnwrap(window.contentView), "15-large-type")
    }
}
