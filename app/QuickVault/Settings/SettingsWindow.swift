import AppKit
import QuickVaultCore
import SwiftUI

/// The settings window: one instance, a normal titled window with the tabs General,
/// Security and Accounts.
///
/// Opening it activates the app (unlike the panel). When it closes, `WindowActivation`
/// keeps the app active while another own window or the panel is on screen; otherwise the
/// app that was active before is activated again, so no window-less app stays active.
@MainActor
final class SettingsWindowController: NSObject, NSWindowDelegate {
    private let makeModel: () -> SettingsModel
    private let activation: WindowActivation
    private var window: NSWindow?
    private var model: SettingsModel?

    init(activation: WindowActivation, makeModel: @escaping () -> SettingsModel) {
        self.activation = activation
        self.makeModel = makeModel
    }

    var isOpen: Bool { window != nil }

    func show() {
        activation.windowWillOpen()
        if let window, let model {
            model.refresh()
            window.makeKeyAndOrderFront(nil)
            return
        }
        let model = makeModel()
        model.refresh()
        let hosting = NSHostingController(rootView: SettingsView(model: model))
        let window = NSWindow(contentViewController: hosting)
        window.styleMask = [.titled, .closable, .miniaturizable]
        window.title = String(localized: "QuickVault Settings")
        window.setAccessibilityLabel(window.title)
        window.isReleasedWhenClosed = false
        window.delegate = self
        self.window = window
        self.model = model
        window.center()
        window.makeKeyAndOrderFront(nil)
    }

    func close() {
        window?.close()
    }

    func windowWillClose(_ notification: Notification) {
        guard let window, notification.object as? NSWindow === window else { return }
        self.window = nil
        // A running shortcut recording ends: the live shortcut is registered again.
        model?.windowWillClose()
        model = nil
        // The SwiftUI view goes with the window.
        window.contentViewController = nil
        activation.windowDidClose()
    }

    /// The confirmation of "Remove…" (a modal alert).
    static func confirmRemove(account: AccountView, message: String) -> Bool {
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = String(localized: "Remove \(account.email) from this Mac?")
        alert.informativeText = message
        alert.addButton(withTitle: String(localized: "Remove"))
        alert.addButton(withTitle: String(localized: "Cancel"))
        return alert.runModal() == .alertFirstButtonReturn
    }
}

/// The settings window's content.
struct SettingsView: View {
    @ObservedObject var model: SettingsModel

    var body: some View {
        TabView {
            GeneralSettingsView(model: model)
                .tabItem { Label("General", systemImage: "gearshape") }
            SecuritySettingsView(model: model)
                .tabItem { Label("Security", systemImage: "lock") }
            AccountsSettingsView(model: model)
                .tabItem { Label("Accounts", systemImage: "person.2") }
        }
        .padding(20)
        .frame(width: 520, height: 360)
    }
}

// MARK: General

private struct GeneralSettingsView: View {
    @ObservedObject var model: SettingsModel

    var body: some View {
        Form {
            LabeledContent("Shortcut") {
                HotKeyRecorder(
                    combo: model.settings.hotkey,
                    onRecord: { combo throws(HotKeyError) in try model.changeHotkey(to: combo) },
                    onRecordingChanged: model.hotkeyRecordingChanged,
                    stopSignal: model.hotkeyRecordingResets)
            }
            VStack(alignment: .leading, spacing: 4) {
                Toggle(
                    "Start at login",
                    isOn: Binding(get: { model.startAtLogin }, set: { model.setStartAtLogin($0) }))
                    .accessibilityLabel(Text("Start at login"))
                if let error = model.startAtLoginError {
                    Text(error)
                        .font(.caption)
                        .foregroundStyle(.red)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityLabel(error)
                }
            }
            Toggle(
                "Check for updates automatically",
                isOn: Binding(
                    get: { model.automaticallyChecksForUpdates },
                    set: { model.setAutomaticallyChecksForUpdates($0) }))
                .disabled(!model.canChangeUpdateSettings)
                .accessibilityLabel(Text("Check for updates automatically"))
            Text("QuickVault uses the language of your Mac.")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
        .formStyle(.grouped)
    }
}

// MARK: Security

private struct SecuritySettingsView: View {
    @ObservedObject var model: SettingsModel

    var body: some View {
        Form {
            VStack(alignment: .leading, spacing: 4) {
                Picker(
                    "Lock after",
                    selection: Binding(
                        get: { model.settings.lockTimeoutMinutes },
                        set: { model.setLockTimeout(minutes: $0) })
                ) {
                    ForEach(SettingsModel.lockTimeoutOptions, id: \.self) { minutes in
                        Text(Self.timeoutLabel(minutes)).tag(minutes)
                    }
                }
                .accessibilityLabel(Text("Lock after"))
                if let message = model.policyLimitMessage {
                    Label(message, systemImage: "building.2")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .accessibilityLabel(message)
                }
            }
            Picker(
                "Clear clipboard after",
                selection: Binding(
                    get: { model.settings.clipboardSeconds },
                    set: { model.setClipboardSeconds($0) })
            ) {
                ForEach(SettingsModel.clipboardOptions, id: \.self) { seconds in
                    Text("\(seconds) seconds").tag(seconds)
                }
            }
            .accessibilityLabel(Text("Clear clipboard after"))
            Toggle(
                "Copy the verification code after fill",
                isOn: Binding(
                    get: { model.settings.copyTOTPAfterFill },
                    set: { model.setCopyTOTPAfterFill($0) }))
                .accessibilityLabel(Text("Copy the verification code after fill"))
            VStack(alignment: .leading, spacing: 4) {
                Toggle(
                    "Unlock with Touch ID",
                    isOn: Binding(
                        get: { model.settings.touchIDEnabled && model.isTouchIDAvailable },
                        set: { model.setTouchIDEnabled($0) }))
                    .disabled(!model.isTouchIDAvailable)
                    .accessibilityLabel(Text("Unlock with Touch ID"))
                if let message = model.touchIDUnavailableMessage {
                    Text(message)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .accessibilityLabel(message)
                }
            }
        }
        .formStyle(.grouped)
    }

    private static func timeoutLabel(_ minutes: Int) -> String {
        minutes < 60 ? String(localized: "\(minutes) minutes") : String(localized: "\(minutes / 60) hours")
    }
}

// MARK: Accounts

private struct AccountsSettingsView: View {
    @ObservedObject var model: SettingsModel

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            List(model.accounts, id: \.id, selection: $model.selectedAccountId) { account in
                AccountRow(account: account).tag(account.id)
            }
            .accessibilityLabel(Text("Accounts"))
            if let error = model.accountError {
                Label(error.message, systemImage: "exclamationmark.triangle")
                    .foregroundStyle(.red)
                    .accessibilityLabel(error.message)
            }
            HStack {
                Button("Add Account…", action: model.addAccount)
                Spacer()
                Button("Lock", action: model.lockSelected)
                    .disabled(model.selectedAccount?.unlocked != true)
                Button("Sync Now", action: model.syncSelected)
                    .disabled(model.selectedAccount?.unlocked != true)
                Button("Remove…", action: model.removeSelected)
                    .disabled(!model.canRemoveSelected)
            }
        }
    }
}

private struct AccountRow: View {
    let account: AccountView

    var body: some View {
        HStack {
            Image(systemName: account.unlocked ? "lock.open.fill" : "lock.fill")
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: account.email)
                Text(verbatim: account.serverLabel)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Spacer()
            Text(account.unlocked ? String(localized: "Unlocked") : String(localized: "Locked"))
                .font(.caption)
                .foregroundStyle(.secondary)
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel(Text(verbatim: "\(account.email), \(account.serverLabel), ")
            + Text(account.unlocked ? "Unlocked" : "Locked"))
    }
}
