import AppKit
import Combine
import QuickVaultCore

/// The menu bar item: a lock icon and a menu with the accounts and the app commands.
///
/// The icon is `lock.fill` while every account is locked and `lock.open.fill` while any
/// account is unlocked. The menu is built again each time it opens, from a fresh account
/// list.
@MainActor
final class StatusItemController: NSObject, NSMenuDelegate {
    /// The menu bar icons in the asset catalog (template images).
    static let unlockedIcon = "StatusIcon"
    static let lockedIcon = "StatusIconLocked"

    private let appState: AppState
    /// `nil` while the app has no updater (no signing key): the menu item stays off.
    private let updater: (any AppUpdating)?
    private var statusItem: NSStatusItem?
    private var cancellables = Set<AnyCancellable>()

    /// The asset name of the icon the status item shows now.
    private(set) var iconName = StatusItemController.lockedIcon

    init(appState: AppState, updater: (any AppUpdating)? = nil) {
        self.appState = appState
        self.updater = updater
        super.init()
        updateIcon(anyUnlocked: appState.anyUnlocked)
        // `@Published` sends the new value before it is stored: use the value, not the state.
        appState.$accounts
            .map { $0.contains(where: \.unlocked) }
            .removeDuplicates()
            .sink { [weak self] anyUnlocked in self?.updateIcon(anyUnlocked: anyUnlocked) }
            .store(in: &cancellables)
    }

    /// Puts the item in the menu bar. (The tests do not call it: they test `makeMenu()`
    /// and `iconName` without a status item.)
    func install() {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        let menu = NSMenu()
        menu.delegate = self
        item.menu = menu
        item.button?.toolTip = "QuickVault"
        statusItem = item
        updateIcon(anyUnlocked: appState.anyUnlocked)
    }

    /// A new menu with the current state.
    func makeMenu() -> NSMenu {
        let menu = NSMenu()
        populate(menu)
        return menu
    }

    // MARK: NSMenuDelegate

    func menuNeedsUpdate(_ menu: NSMenu) {
        appState.refreshAccounts()
        populate(menu)
    }

    // MARK: Building

    /// The menu (spec 7.6): "Search Vault", the accounts under a title, the sync and lock
    /// commands, then settings, updates and quit.
    private func populate(_ menu: NSMenu) {
        menu.removeAllItems()
        menu.autoenablesItems = false

        let open = command("openPanel", String(localized: "Search Vault"), #selector(openPanel(_:)))
        let hotkey = appState.settings.hotkey
        if let key = hotkey.menuKeyEquivalent {
            open.keyEquivalent = key
            open.keyEquivalentModifierMask = hotkey.modifiers
        }
        open.image = NSImage(named: Self.unlockedIcon)
        menu.addItem(open)
        menu.addItem(.separator())

        let header = NSMenuItem.sectionHeader(title: String(localized: "Accounts"))
        header.identifier = NSUserInterfaceItemIdentifier("accountsHeader")
        header.isEnabled = false
        header.setAccessibilityLabel(header.title)
        menu.addItem(header)
        if appState.accounts.isEmpty {
            let row = NSMenuItem(title: String(localized: "No accounts"), action: nil, keyEquivalent: "")
            row.identifier = NSUserInterfaceItemIdentifier("noAccounts")
            row.isEnabled = false
            row.setAccessibilityLabel(row.title)
            menu.addItem(row)
        }
        for account in appState.accounts {
            menu.addItem(accountItem(account))
        }
        addAccountWarnings(to: menu)
        menu.addItem(command("addAccount", String(localized: "Add Account…"), #selector(addAccount(_:))))
        menu.addItem(.separator())

        let sync = command("syncNow", String(localized: "Sync Now"), #selector(syncNow(_:)))
        sync.isEnabled = appState.anyUnlocked && appState.syncStatus != .syncing
        menu.addItem(sync)
        // A failed sync stays visible until the next successful sync. The text is the fixed
        // message of the error: no server text, no item data.
        if case .failed(let error) = appState.syncStatus {
            let row = NSMenuItem(
                title: String(localized: "Sync failed: \(error.message)"), action: nil, keyEquivalent: "")
            row.identifier = NSUserInterfaceItemIdentifier("syncFailed")
            row.isEnabled = false
            row.image = NSImage(
                systemSymbolName: "exclamationmark.triangle", accessibilityDescription: String(localized: "Error"))
            row.setAccessibilityLabel(row.title)
            menu.addItem(row)
        }
        let lockAll = command("lockAll", String(localized: "Lock All"), #selector(lockAll(_:)))
        lockAll.isEnabled = appState.anyUnlocked
        menu.addItem(lockAll)
        if case .failed = appState.hotkeyStatus {
            let row = NSMenuItem(
                title: String(localized: "Shortcut could not be registered"), action: nil, keyEquivalent: "")
            row.identifier = NSUserInterfaceItemIdentifier("hotkeyFailed")
            row.isEnabled = false
            row.setAccessibilityLabel(row.title)
            menu.addItem(row)
        }
        menu.addItem(.separator())

        let settings = command("settings", String(localized: "Settings…"), #selector(openSettings(_:)))
        settings.keyEquivalent = ","
        menu.addItem(settings)
        let check = command(
            "checkForUpdates", String(localized: "Check for Updates…"), #selector(checkForUpdates(_:)))
        check.isEnabled = updater?.canCheckForUpdates ?? false
        menu.addItem(check)
        let quit = command("quit", String(localized: "Quit QuickVault"), #selector(quit(_:)))
        quit.keyEquivalent = "q"
        menu.addItem(quit)
    }

    /// "Sign in again" for each account with an ended session, and a warning with "Remove
    /// and add again" for each account with a changed key. Both vaults stay open.
    private func addAccountWarnings(to menu: NSMenu) {
        for account in appState.accounts where appState.sessionExpiredAccounts.contains(account.id) {
            let item = command(
                "signInAgain.\(account.id)", String(localized: "Sign in again: \(account.email)"),
                #selector(signInAgain(_:)))
            item.representedObject = account.id
            item.image = NSImage(
                systemSymbolName: "person.crop.circle.badge.exclamationmark",
                accessibilityDescription: String(localized: "Session expired"))
            menu.addItem(item)
        }
        for account in appState.accounts where appState.keyRotatedAccounts.contains(account.id) {
            let warning = NSMenuItem(
                title: String(localized: "Encryption key changed: \(account.email)"), action: nil,
                keyEquivalent: "")
            warning.identifier = NSUserInterfaceItemIdentifier("keyRotated.\(account.id)")
            warning.isEnabled = false
            warning.image = NSImage(
                systemSymbolName: "exclamationmark.triangle", accessibilityDescription: String(localized: "Error"))
            warning.setAccessibilityLabel(warning.title)
            menu.addItem(warning)
            let remove = command(
                "removeAndAddAgain.\(account.id)", String(localized: "Remove and add again"),
                #selector(removeAndAddAgain(_:)))
            remove.representedObject = account.id
            remove.indentationLevel = 1
            remove.setAccessibilityLabel(String(localized: "Remove and add again: \(account.email)"))
            menu.addItem(remove)
        }
    }

    private func command(_ id: String, _ title: String, _ action: Selector) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: action, keyEquivalent: "")
        item.target = self
        item.identifier = NSUserInterfaceItemIdentifier(id)
        item.setAccessibilityLabel(title)
        return item
    }

    /// One row per account: e-mail, server label and the lock state (icon and VoiceOver).
    /// A click unlocks a locked account (Task 10's window) and locks an unlocked one.
    private func accountItem(_ account: AccountView) -> NSMenuItem {
        let state = account.unlocked ? String(localized: "Unlocked") : String(localized: "Locked")
        let item = NSMenuItem(
            title: "\(account.email) · \(account.serverLabel)",
            action: #selector(accountSelected(_:)),
            keyEquivalent: "")
        item.target = self
        item.identifier = NSUserInterfaceItemIdentifier("account.\(account.id)")
        item.representedObject = account.id
        item.image = Self.accountRowImage(unlocked: account.unlocked)
        item.toolTip = account.unlocked
            ? String(localized: "Click to lock this account.")
            : String(localized: "Click to unlock this account.")
        item.setAccessibilityLabel("\(account.email), \(account.serverLabel), \(state)")
        return item
    }

    /// The dot of an account row: green when the account is unlocked, orange when it is
    /// locked. The state is also in the image description and the row's label.
    static func accountRowImage(unlocked: Bool) -> NSImage {
        let color = NSColor(named: unlocked ? "Success" : "Warning") ?? (unlocked ? .systemGreen : .systemOrange)
        let image = NSImage(size: NSSize(width: 8, height: 8), flipped: false) { rect in
            color.setFill()
            NSBezierPath(ovalIn: rect).fill()
            return true
        }
        image.isTemplate = false
        image.accessibilityDescription = unlocked ? String(localized: "Unlocked") : String(localized: "Locked")
        return image
    }

    private func updateIcon(anyUnlocked: Bool) {
        iconName = anyUnlocked ? Self.unlockedIcon : Self.lockedIcon
        guard let button = statusItem?.button else { return }
        let description = anyUnlocked
            ? String(localized: "QuickVault, an account is unlocked")
            : String(localized: "QuickVault, all accounts are locked")
        let image = NSImage(named: iconName)
        image?.isTemplate = true
        image?.accessibilityDescription = description
        button.image = image
        button.setAccessibilityLabel(description)
    }

    // MARK: Actions

    @objc private func accountSelected(_ sender: NSMenuItem) {
        guard let id = sender.representedObject as? String,
              let account = appState.accounts.first(where: { $0.id == id })
        else { return }
        if account.unlocked {
            appState.lock(accountId: account.id)
        } else {
            appState.onUnlockRequested(account)
        }
    }

    @objc private func openPanel(_ sender: NSMenuItem) { appState.onOpenPanel() }

    @objc private func lockAll(_ sender: NSMenuItem) { appState.onLockAll() }

    @objc private func syncNow(_ sender: NSMenuItem) { appState.onSyncNow() }

    @objc private func signInAgain(_ sender: NSMenuItem) {
        guard let account = account(of: sender) else { return }
        appState.onSignInAgain(account)
    }

    @objc private func removeAndAddAgain(_ sender: NSMenuItem) {
        guard let account = account(of: sender) else { return }
        appState.onRemoveAndAddAgain(account)
    }

    private func account(of item: NSMenuItem) -> AccountView? {
        guard let id = item.representedObject as? String else { return nil }
        return appState.accounts.first { $0.id == id }
    }

    @objc private func addAccount(_ sender: NSMenuItem) { appState.onAddAccount() }

    @objc private func checkForUpdates(_ sender: NSMenuItem) { updater?.checkForUpdates() }

    @objc private func openSettings(_ sender: NSMenuItem) { appState.onOpenSettings() }

    @objc private func quit(_ sender: NSMenuItem) { NSApp.terminate(nil) }
}
