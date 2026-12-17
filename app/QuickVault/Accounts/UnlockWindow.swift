import SwiftUI

/// The unlock window's content: the account, the master password and Touch ID.
struct UnlockView: View {
    @ObservedObject var model: UnlockModel

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Unlock your vault").font(.headline)
            if let notice = model.notice {
                Text(notice)
                    .accessibilityLabel(notice)
            }
            if model.accounts.count > 1 {
                Picker("Account", selection: $model.selectedAccountId) {
                    ForEach(model.accounts, id: \.id) { account in
                        Text(verbatim: "\(account.email) — \(account.serverLabel)").tag(Optional(account.id))
                    }
                }
                .accessibilityLabel(Text("Account"))
            } else if let account = model.selectedAccount {
                Text(verbatim: "\(account.email) — \(account.serverLabel)")
                    .foregroundStyle(.secondary)
            }
            SecureField("Master password", text: $model.password)
                .textContentType(.password)
                .onSubmit(unlock)
            if let error = model.error {
                Label(error.message, systemImage: "exclamationmark.triangle")
                    .foregroundStyle(.red)
                    .accessibilityLabel(error.message)
            }
            HStack {
                if model.offersRemove {
                    Button("Remove and add again", action: model.removeAndAddAgain)
                }
                Spacer()
                if model.isBusy { ProgressView().controlSize(.small) }
                if model.canUseTouchID {
                    Button {
                        Task { @MainActor in await model.unlockWithTouchID() }
                    } label: {
                        Label("Touch ID", systemImage: "touchid")
                    }
                    .accessibilityLabel(Text("Unlock with Touch ID"))
                }
                Button("Unlock", action: unlock)
                    .keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(width: 380)
        .disabled(model.isBusy)
    }

    private func unlock() {
        Task { @MainActor in await model.unlock() }
    }
}
