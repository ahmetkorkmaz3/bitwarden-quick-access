import AppKit
import SwiftUI

/// The unlock screen inside the panel (Plan 6): the lock, the account, then Touch ID first
/// (when the account has an entry) or the master password field. It works with the same
/// `UnlockModel` as the unlock window.
struct PanelUnlockView: View {
    @ObservedObject var model: UnlockModel

    var body: some View {
        VStack(spacing: Theme.Space.m) {
            Image(systemName: "lock.fill")
                .font(.system(size: 20, weight: .semibold))
                .foregroundStyle(.white)
                .frame(width: 44, height: 44)
                .background(
                    LinearGradient(colors: [Theme.brand, Theme.brandDeep], startPoint: .top, endPoint: .bottom),
                    in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                .accessibilityHidden(true)
            Text(String(localized: "Vault is locked"))
                .font(.system(size: 15, weight: .bold))
                .foregroundStyle(Theme.textPrimary)
                .accessibilityAddTraits(.isHeader)
            account
            Group {
                switch model.method {
                case .touchID: touchIDSection
                case .password: passwordSection
                }
            }
            .frame(width: 300)
            if let error = model.error {
                Label(error.message, systemImage: "exclamationmark.triangle.fill")
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.danger)
                    .lineLimit(2)
                    .accessibilityLabel(error.message)
            }
            if model.offersRemove {
                Button(String(localized: "Remove and add again"), action: model.removeAndAddAgain)
                    .controlSize(.small)
            }
        }
        .padding(Theme.Space.xl)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .disabled(model.isBusy)
        .task { await model.start() }
    }

    @ViewBuilder
    private var account: some View {
        if model.accounts.count > 1 {
            Picker(String(localized: "Account"), selection: $model.selectedAccountId) {
                ForEach(model.accounts, id: \.id) { account in
                    Text(verbatim: "\(account.email) · \(account.serverLabel)").tag(Optional(account.id))
                }
            }
            .labelsHidden()
            .frame(width: 300)
            .accessibilityLabel(Text(String(localized: "Account")))
        } else if let account = model.selectedAccount {
            HStack(spacing: Theme.Space.s) {
                Circle().fill(Theme.warning).frame(width: 8, height: 8).accessibilityHidden(true)
                Text(verbatim: "\(account.email) · \(account.serverLabel)")
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.textSecondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
            .frame(maxWidth: 400)
            .accessibilityElement(children: .combine)
        }
    }

    private var touchIDSection: some View {
        VStack(spacing: Theme.Space.s) {
            Button(action: unlockWithTouchID) {
                Label(String(localized: "Unlock with Touch ID"), systemImage: "touchid")
                    .frame(maxWidth: .infinity)
            }
            .buttonStyle(PrimaryButtonStyle())
            .keyboardShortcut(.defaultAction)
            HStack {
                if model.isBusy { ProgressView().controlSize(.small) }
                Spacer()
                Button(String(localized: "Use master password"), action: model.usePassword)
                    .buttonStyle(.link)
            }
        }
    }

    private var passwordSection: some View {
        VStack(spacing: Theme.Space.s) {
            PanelSecureField(
                text: $model.password,
                placeholder: String(localized: "Master password"),
                onSubmit: unlock)
                .frame(height: 28)
            HStack {
                if model.canUseTouchID {
                    Button(String(localized: "Use Touch ID"), action: model.useTouchID)
                        .buttonStyle(.link)
                }
                Spacer()
                if model.isBusy { ProgressView().controlSize(.small) }
                Button(String(localized: "Unlock"), action: unlock)
                    .buttonStyle(PrimaryButtonStyle())
            }
        }
    }

    private func unlockWithTouchID() {
        Task { @MainActor in await model.unlockWithTouchID() }
    }

    private func unlock() {
        Task { @MainActor in await model.unlock() }
    }
}

/// The master password field of the panel. It is an `NSSecureTextField`: SwiftUI focus does
/// not reach a field in a non-activating panel, so the field takes the keyboard itself
/// when it shows. Enter submits.
struct PanelSecureField: NSViewRepresentable {
    @Binding var text: String
    let placeholder: String
    let onSubmit: () -> Void

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeNSView(context: Context) -> NSSecureTextField {
        let field = NSSecureTextField()
        field.placeholderString = placeholder
        field.setAccessibilityLabel(placeholder)
        field.font = .systemFont(ofSize: 13)
        field.bezelStyle = .roundedBezel
        field.focusRingType = .default
        field.contentType = .password
        field.delegate = context.coordinator
        field.stringValue = text
        DispatchQueue.main.async { [weak field] in
            guard let field, let window = field.window else { return }
            window.makeFirstResponder(field)
        }
        return field
    }

    func updateNSView(_ field: NSSecureTextField, context: Context) {
        context.coordinator.parent = self
        if field.stringValue != text { field.stringValue = text }
    }

    @MainActor
    final class Coordinator: NSObject, NSTextFieldDelegate {
        var parent: PanelSecureField

        init(_ parent: PanelSecureField) { self.parent = parent }

        func controlTextDidChange(_ notification: Notification) {
            guard let field = notification.object as? NSTextField else { return }
            parent.text = field.stringValue
        }

        func control(_ control: NSControl, textView: NSTextView, doCommandBy commandSelector: Selector) -> Bool {
            guard commandSelector == #selector(NSResponder.insertNewline(_:)) else { return false }
            parent.onSubmit()
            return true
        }
    }
}
