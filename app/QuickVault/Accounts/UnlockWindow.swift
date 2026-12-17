import SwiftUI

/// The unlock window's content: the account, then Touch ID first (when the account has an
/// entry) or the master password field.
struct UnlockView: View {
    @ObservedObject var model: UnlockModel
    @FocusState private var passwordFocused: Bool

    var body: some View {
        VStack(spacing: 0) {
            HeroHeader(
                title: String(localized: "Unlock your vault"),
                subtitle: model.accounts.count > 1 ? nil : model.selectedAccount.map { "\($0.email) · \($0.serverLabel)" })
            form
        }
        .frame(width: 380)
        .background(Theme.surface)
        .disabled(model.isBusy)
        .task { await model.start() }
        .onChange(of: model.method) { _, method in
            passwordFocused = method == .password
        }
    }

    private var form: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let notice = model.notice {
                Text(notice)
                    .accessibilityLabel(notice)
            }
            if model.accounts.count > 1 {
                Picker("Account", selection: $model.selectedAccountId) {
                    ForEach(model.accounts, id: \.id) { account in
                        Text(verbatim: "\(account.email) · \(account.serverLabel)").tag(Optional(account.id))
                    }
                }
                .accessibilityLabel(Text("Account"))
            }
            switch model.method {
            case .touchID:
                touchIDSection
            case .password:
                passwordSection
            }
            if let error = model.error {
                Label(error.message, systemImage: "exclamationmark.triangle.fill")
                    .foregroundStyle(Theme.danger)
                    .accessibilityLabel(error.message)
            }
            if model.offersRemove {
                HStack {
                    Spacer()
                    Button("Remove and add again", action: model.removeAndAddAgain)
                }
            }
        }
        .padding(Theme.Space.xxl)
        .tint(Theme.brand)
    }

    /// The first method when the account has an entry: one Touch ID button.
    private var touchIDSection: some View {
        VStack(spacing: 10) {
            Button(action: unlockWithTouchID) {
                Label("Unlock with Touch ID", systemImage: "touchid")
                    .frame(maxWidth: .infinity)
            }
            .buttonStyle(PrimaryButtonStyle())
            .keyboardShortcut(.defaultAction)
            HStack {
                if model.isBusy { ProgressView().controlSize(.small) }
                Spacer()
                Button("Use master password", action: model.usePassword)
                    .buttonStyle(.link)
            }
        }
    }

    private var passwordSection: some View {
        VStack(alignment: .leading, spacing: 12) {
            SecureField("Master password", text: $model.password)
                .textContentType(.password)
                .focused($passwordFocused)
                .onSubmit(unlock)
            HStack {
                if model.canUseTouchID {
                    Button("Use Touch ID", action: model.useTouchID)
                        .buttonStyle(.link)
                }
                Spacer()
                if model.isBusy { ProgressView().controlSize(.small) }
                Button("Unlock", action: unlock)
                    .buttonStyle(PrimaryButtonStyle())
                    .keyboardShortcut(.defaultAction)
            }
        }
        .onAppear { passwordFocused = true }
    }

    private func unlockWithTouchID() {
        Task { @MainActor in await model.unlockWithTouchID() }
    }

    private func unlock() {
        Task { @MainActor in await model.unlock() }
    }
}
