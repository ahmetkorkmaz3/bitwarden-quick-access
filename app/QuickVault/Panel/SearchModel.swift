import AppKit
import Combine
import QuickVaultCore

/// What the panel shows.
enum PanelState: Equatable {
    /// No account is added: the panel shows an "Add an account" row.
    case noAccounts
    /// Every account is locked: the panel shows an unlock row per account.
    case allLocked([AccountView])
    /// At least one account is open: the panel shows the search results.
    case ready
}

/// Which side of the panel the arrow keys move in. The search field keeps the keyboard in
/// both cases.
enum PanelFocus: Equatable {
    case list
    case detail
}

/// The shortcuts of the panel: the ⌘ keys (`SearchPanel.performKeyEquivalent`) and ⌘↩, ⌥↩
/// (`SearchPanel.sendEvent`).
enum PanelShortcut: Equatable {
    /// ⌘C: the password or the main secret field.
    case copyPrimary
    /// ⇧⌘C
    case copyUsername
    /// ⌥⌘C
    case copyTOTP
    /// ⌘L
    case largeType
    /// ⌘O
    case openURL
    /// ⌘R: shows or hides the selected field.
    case toggleReveal
    /// ⌘↩: fills the login and presses Return.
    case fillAndSubmit
    /// ⌥↩: fills the TOTP code.
    case fillTOTP
    /// ⌘I: opens the detail of the selected item.
    case showDetails
    /// ⌘K: shows the action menu.
    case actions
    /// ⌘/: shows the shortcut list.
    case shortcuts
    /// ⌘U: shows the unlock screen for the locked accounts.
    case unlock

    /// The shortcut of a key press, or `nil`. `characters` is the event's
    /// `charactersIgnoringModifiers` (it follows the keyboard layout).
    init?(characters: String, modifiers: NSEvent.ModifierFlags) {
        let flags = modifiers.intersection([.command, .shift, .option, .control])
        switch (characters.lowercased(), flags) {
        case ("c", [.command]): self = .copyPrimary
        case ("c", [.command, .shift]): self = .copyUsername
        case ("c", [.command, .option]): self = .copyTOTP
        case ("l", [.command]): self = .largeType
        case ("o", [.command]): self = .openURL
        case ("r", [.command]): self = .toggleReveal
        case ("i", [.command]): self = .showDetails
        case ("k", [.command]): self = .actions
        case ("/", [.command]): self = .shortcuts
        case ("u", [.command]): self = .unlock
        // Return, or Enter of the keypad.
        case ("\r", [.command]), ("\u{3}", [.command]): self = .fillAndSubmit
        case ("\r", [.option]), ("\u{3}", [.option]): self = .fillTOTP
        default: return nil
        }
    }
}

/// The one-time code of the detail.
enum TotpDisplay: Equatable {
    /// The item has no TOTP, or the panel is hidden.
    case none
    case code(TotpCode)
    /// The item asks for the master password first (an item action asks for it).
    case needsReprompt
    /// The code could not be made.
    case unavailable
}

/// The button of a panel notice ("Open System Settings").
struct NoticeAction {
    let title: String
    let perform: @MainActor () -> Void
}

/// One hint of the footer: the keys and what they do.
struct FooterHint: Equatable, Identifiable {
    let keys: String
    let title: String
    var id: String { keys }
}

/// The state of the search panel: the query, the result rows, the selection and the detail
/// of the selected item.
///
/// - The search runs synchronously on each change of `query` (limit 50, no debounce). The
///   core answers in a few milliseconds. The empty query gives the core's order (frequent
///   and recent items). A keystroke never waits for a sync that holds the vault: see
///   `pendingSearch`.
/// - The model calls only `vault.search`, `vault.trySearch`, `vault.item` and, when a
///   detail loads, `vault.reveal(purpose: .display)` for the `plain` fields (never
///   guarded, so no reprompt). The account list comes from `AppState.accounts`, which the
///   app refreshes.
/// - The item actions (copy, reveal, TOTP, large type, URL) are hooks: the `on...`
///   closures. `ItemActions.connectHooks()` sets them. By default they do nothing.
/// - `plainValues` holds the values of the plain fields. `revealed` holds the secret values
///   the user chose to show (`ItemActions` fills it). A change of the selection, the hide
///   of the panel and a lock (the accounts change) empty both. Secret and password fields
///   stay masked.
/// - TOTP: while the panel shows (`panelDidShow` to `panelDidHide`) and the selected item
///   has TOTP, `vault.totp` runs once per second. No timer runs otherwise.
/// - Nothing of an item is logged.
@MainActor
final class SearchModel: ObservableObject {
    /// The mask of a hidden value.
    static let mask = "••••••••"
    /// The text of a plain field whose value could not be read.
    static let unavailable = "—"
    static let searchLimit: UInt32 = 50
    /// The most suggestions the panel shows for an empty query (spec 2.2).
    static let suggestionLimit = 3
    /// How long `notice` stays.
    static let noticeDuration: Duration = .seconds(2)
    /// The interval of the one-time code reads.
    static let totpInterval: Duration = .seconds(1)
    /// How long a search waits before it tries a busy vault again (see `runSearch`).
    static let busyRetryDelay: Duration = .milliseconds(50)

    @Published var query = "" {
        didSet {
            if query != oldValue {
                userMoved = true
                runSearch(waits: false)
            }
        }
    }
    @Published private(set) var rows: [ItemRow] = []
    /// The selected result row (`ready`) or unlock row (`allLocked`).
    @Published private(set) var selection = 0
    @Published private(set) var detail: ItemDetail?
    /// True when `vault.item` failed for the selected row: the detail shows a fixed message.
    @Published private(set) var detailLoadFailed = false
    /// The values shown in clear text, by field. Task 8 fills it.
    @Published var revealed: [FieldKey: String] = [:]
    /// The values of the detail's `plain` fields (`vault.reveal(purpose: .display)`).
    @Published private(set) var plainValues: [FieldKey: String] = [:]
    @Published private(set) var state: PanelState = .noAccounts
    /// The locked accounts while at least one account is open (the "N locked accounts"
    /// hint).
    @Published private(set) var lockedAccounts: [AccountView] = []
    /// True when more than one account is added: the rows show their account.
    @Published private(set) var showsAccountLabel = false
    @Published private(set) var focus: PanelFocus = .list
    /// The selected field of the detail (`detail.fields` index). The arrow keys move it while
    /// `focus == .detail`.
    @Published private(set) var selectedField = 0
    /// The one-time code of the selected item, while the panel shows.
    @Published private(set) var totp: TotpDisplay = .none
    /// A short message in the panel ("Hidden by your organization", an error). It goes away
    /// after `noticeDuration`.
    @Published private(set) var notice: String?
    /// The button of `notice`, if any. A notice with a button stays until the panel hides or
    /// another notice comes: the user needs the time to click it.
    @Published private(set) var noticeAction: NoticeAction?

    /// The app that was frontmost when the panel opened (`panelDidShow(target:)`), or `nil`.
    /// Every search carries its context (`searchContext`).
    private(set) var target: FillTarget?
    /// The active tab URL of `target` (a browser), once read (`pageURLDidLoad`). Never logged.
    private(set) var pageURL: URL?

    /// The AppKit field of `SearchField`. `PanelController.show()` makes it the first
    /// responder.
    weak var searchField: NSTextField?

    // MARK: Hooks

    /// "Add an account" was chosen. The default opens the login window (`AppState`).
    var onAddAccountRequested: () -> Void
    /// An unlock row was chosen (its account), or the locked hint (`nil`: the unlock window
    /// lets the user choose). The default opens the unlock window (`AppState`).
    var onUnlockRequested: (AccountView?) -> Void
    /// Task 8: copies a field of an item. No-op until then.
    var onCopy: (ItemRef, FieldKey) -> Void = { _, _ in }
    /// Task 8: copies the TOTP code. No-op until then.
    var onCopyTOTP: (ItemRef) -> Void = { _ in }
    /// Task 8: shows a field in large type. No-op until then.
    var onLargeType: (ItemRef, FieldKey) -> Void = { _, _ in }
    /// Task 8: opens a URL of an item (`UriView.index`). No-op until then.
    var onOpenURL: (ItemRef, UInt32) -> Void = { _, _ in }
    /// Task 8: shows or hides a field (fills or empties `revealed`). No-op until then.
    var onToggleReveal: (ItemRef, FieldKey) -> Void = { _, _ in }
    /// Plan 4: fills the item into the target app (`FillController`). The target is passed
    /// here because `panelDidHide()` forgets it. No-op until the app sets it.
    var onFill: (ItemRef, FillMode, FillTarget) -> Void = { _, _, _ in }

    private let appState: AppState
    private let clock: any ClockProtocol
    /// The item whose detail and values are loaded (`nil`: none).
    private var loadedItem: ItemRef?
    private var accountsSubscription: AnyCancellable?
    private var vaultSubscription: AnyCancellable?
    /// True from `panelDidShow(target:)` to `panelDidHide()`.
    private(set) var isShown = false
    private var totpTimer: (any ScheduledAction)?
    private var noticeTimer: (any ScheduledAction)?
    /// True when a keystroke search found the vault busy (a sync applies, M-5): `rows`
    /// belong to an older query. `vaultDidChange()` or `busyRetry` searches again.
    private(set) var pendingSearch = false
    private var busyRetry: (any ScheduledAction)?
    /// True when the user typed or moved the selection since the panel showed: a late page
    /// URL then does not reorder the rows under the user.
    private var userMoved = false

    init(appState: AppState, clock: any ClockProtocol = SystemClock()) {
        self.appState = appState
        self.clock = clock
        onAddAccountRequested = { [weak appState] in appState?.onAddAccount() }
        onUnlockRequested = { [weak appState] in appState?.onUnlockRequested($0) }
        apply(accounts: appState.accounts)
        // `@Published` sends the new value before it is stored: use the value.
        accountsSubscription = appState.$accounts
            .dropFirst()
            .sink { [weak self] accounts in
                MainActor.assumeIsolated { self?.apply(accounts: accounts) }
            }
        vaultSubscription = appState.vaultChanges
            .sink { [weak self] in
                MainActor.assumeIsolated { self?.vaultDidChange() }
            }
    }

    // MARK: State

    /// Reads the state again and repeats the search (the panel shows).
    func refresh() {
        apply(accounts: appState.accounts)
    }

    /// The panel shows for `target` (the frontmost app, `nil` when unknown or QuickVault):
    /// read the state again and search with the app context. A browser's page URL comes
    /// later (`pageURLDidLoad`).
    func panelDidShow(target: FillTarget?) {
        isShown = true
        self.target = target
        pageURL = nil
        userMoved = false
        refresh()
    }

    /// The page URL of `target` was read (`nil`: it could not be). A URL of an earlier show
    /// is ignored. When the user has not typed or moved the selection (the query is empty
    /// and the first row is selected), the search runs again so the matching items come
    /// first. Otherwise only the context changes: the next search carries the URL.
    func pageURLDidLoad(_ url: URL?, for target: FillTarget) {
        guard isShown, target == self.target, let url else { return }
        pageURL = url
        guard query.isEmpty, selection == 0, !userMoved else { return }
        runSearch(waits: false)
    }

    /// The context of the searches: the target app and, once read, its page URL.
    var searchContext: SearchContext? {
        guard let target else { return nil }
        return SearchContext(
            url: pageURL?.absoluteString, appBundleId: target.bundleId, appName: target.appName)
    }

    /// The vault content changed (a sync applied changes): search again and load the
    /// selected item's detail again, also when its `ItemRef` is the same (ruling R17). The
    /// selection stays on that item when it is still in the results.
    func vaultDidChange() {
        if pendingSearch {
            // The query changed while the sync held the vault: search the new query now.
            runSearch(reload: true)
            return
        }
        let item = selectedRow?.item
        if state == .ready {
            rows = visibleRows(appState.vault.search(
                query: query, context: searchContext, limit: Self.searchLimit))
        }
        let index = item.flatMap { item in rows.firstIndex { $0.item == item } } ?? 0
        select(index, reload: true)
    }

    /// A lock event: forget every shown value and the detail now, before the accounts are
    /// read again.
    func clearForLock() {
        clearValues()
        clearNotice()
        loadedItem = nil
        if detail != nil { detail = nil }
        if detailLoadFailed { detailLoadFailed = false }
        focus = .list
        refresh()
    }

    /// The panel hid: forget the shown values and the notice, and go back to the list.
    func panelDidHide() {
        isShown = false
        target = nil
        pageURL = nil
        // A retry after the hide would load the detail and the plain values again (R6). The
        // next show searches anyway.
        clearSearchPending()
        clearValues()
        clearNotice()
        focus = .list
        if selectedField != 0 { selectedField = 0 }
    }

    /// Shows `text` in the panel for `noticeDuration`. With an `action` the notice has a
    /// button and stays until the panel hides.
    func showNotice(_ text: String, action: NoticeAction? = nil) {
        noticeTimer?.cancel()
        noticeTimer = nil
        notice = text
        noticeAction = action
        // VoiceOver reads the notice (it is a fixed message, never item data).
        NSAccessibility.post(
            element: NSApp as Any, notification: .announcementRequested,
            userInfo: [.announcement: text, .priority: NSAccessibilityPriorityLevel.high.rawValue])
        guard action == nil else { return }
        noticeTimer = clock.schedule(after: Self.noticeDuration) { [weak self] in
            self?.clearNotice()
        }
    }

    private func clearNotice() {
        noticeTimer?.cancel()
        noticeTimer = nil
        if notice != nil { notice = nil }
        if noticeAction != nil { noticeAction = nil }
    }

    private func apply(accounts: [AccountView]) {
        showsAccountLabel = accounts.count > 1
        let open = accounts.filter(\.unlocked)
        if accounts.isEmpty {
            state = .noAccounts
            lockedAccounts = []
        } else if open.isEmpty {
            state = .allLocked(accounts)
            lockedAccounts = accounts
        } else {
            state = .ready
            lockedAccounts = accounts.filter { !$0.unlocked }
        }
        // The accounts changed or the panel shows: load the detail again.
        runSearch(reload: true)
    }

    /// Searches again and selects the first row. When the first row is the item already
    /// loaded (and `reload` is false), the detail and the values stay as they are. The focus
    /// always goes back to the list (R16): Enter and the arrows act on the new results.
    ///
    /// `waits: false` (a keystroke) uses `trySearch`: when the vault is busy, the rows,
    /// the selection and the focus stay, `pendingSearch` is set and the search runs again
    /// after `busyRetryDelay` (or at `vaultDidChange()`). Typing never blocks on a sync.
    private func runSearch(reload: Bool = false, waits: Bool = true) {
        if state == .ready {
            let perf = Perf.begin("SearchKeystroke")
            if waits {
                rows = visibleRows(appState.vault.search(
                    query: query, context: searchContext, limit: Self.searchLimit))
                Perf.end(perf)
            } else if let found = appState.vault.trySearch(
                query: query, context: searchContext, limit: Self.searchLimit)
            {
                rows = visibleRows(found)
                Perf.end(perf)
            } else {
                markSearchPending()
                return
            }
        } else if !rows.isEmpty {
            rows = []
        }
        clearSearchPending()
        select(0, reload: reload)
        if isDetailOpen { closeDetail() }
        if selectedField != 0 { selectedField = 0 }
    }

    /// The rows the panel shows for a search result: all of them for a query, and for an
    /// empty query only the first `suggestionLimit` items that match the front app or page.
    private func visibleRows(_ found: [ItemRow]) -> [ItemRow] {
        guard query.isEmpty else { return found }
        return Array(found.filter(\.contextMatch).prefix(Self.suggestionLimit))
    }

    private func markSearchPending() {
        pendingSearch = true
        busyRetry?.cancel()
        busyRetry = clock.schedule(after: Self.busyRetryDelay) { [weak self] in
            guard let self, self.pendingSearch else { return }
            self.runSearch(waits: false)
        }
    }

    private func clearSearchPending() {
        pendingSearch = false
        busyRetry?.cancel()
        busyRetry = nil
    }

    // MARK: Selection

    var selectedRow: ItemRow? {
        guard state == .ready, rows.indices.contains(selection) else { return nil }
        return rows[selection]
    }

    /// The number of rows the arrow keys move over.
    private var rowCount: Int {
        switch state {
        case .noAccounts: 1
        case .allLocked(let accounts): accounts.count
        case .ready: rows.count
        }
    }

    /// The user chose a row (a click).
    func select(_ index: Int) {
        userMoved = true
        select(index, reload: false)
    }

    private func select(_ index: Int, reload: Bool) {
        let newSelection = max(0, min(index, rowCount - 1))
        if selection != newSelection { selection = newSelection }
        let item = selectedRow?.item
        if !reload, item != nil, item == loadedItem { return }

        // A reload of the item in the open detail (a sync) keeps the detail open.
        let keepsDetail = reload && isDetailOpen && item != nil && item == loadedItem
        let field = selectedField
        loadedItem = item
        clearValues()
        if focus != .list { focus = .list }
        if selectedField != 0 { selectedField = 0 }
        var failed = false
        if let item {
            do {
                detail = try appState.vault.item(item)
            } catch {
                // Only the fixed message is shown. Nothing of the item is logged.
                detail = nil
                failed = true
            }
        } else if detail != nil {
            detail = nil
        }
        if detailLoadFailed != failed { detailLoadFailed = failed }
        if keepsDetail, let fields = detail?.fields {
            openDetail()
            if fields.indices.contains(field) { selectedField = field }
        }
    }

    /// Forgets every shown value: the plain values, the revealed secrets and the code. The
    /// code timer stops.
    private func clearValues() {
        if !revealed.isEmpty { revealed = [:] }
        if !plainValues.isEmpty { plainValues = [:] }
        stopTOTP()
    }

    // MARK: TOTP

    /// Reads the code of the selected item again and restarts the timer (also after a
    /// reprompt grant). Does nothing while the panel is hidden or the item has no TOTP.
    func reloadTOTP() {
        stopTOTP()
        guard isShown, isDetailOpen, let row = detail?.row, row.hasTotp else { return }
        readTOTP(row.item)
    }

    private func readTOTP(_ item: ItemRef) {
        do {
            totp = .code(try appState.vault.totp(item))
        } catch .repromptRequired {
            // No timer: the code shows after a reprompt (`reloadTOTP`).
            totp = .needsReprompt
            return
        } catch {
            totp = .unavailable
            return
        }
        totpTimer = clock.schedule(after: Self.totpInterval) { [weak self] in
            guard let self, self.isShown, self.detail?.row.item == item else { return }
            self.readTOTP(item)
        }
    }

    private func stopTOTP() {
        totpTimer?.cancel()
        totpTimer = nil
        if totp != .none { totp = .none }
    }

    /// Reads the plain fields of the detail. A field that fails shows `unavailable`; the
    /// other fields still load.
    private func loadPlainValues() {
        guard let detail, detail.fields.contains(where: { $0.sensitivity == .plain }) else { return }
        var values: [FieldKey: String] = [:]
        for field in detail.fields where field.sensitivity == .plain {
            values[field.field] = try? appState.vault.reveal(
                detail.row.item, field: field.field, purpose: .display)
        }
        plainValues = values
    }

    func moveUp() {
        userMoved = true
        if focus == .detail {
            selectedField = max(selectedField - 1, 0)
        } else if selection > 0 {
            select(selection - 1)
        }
    }

    func moveDown() {
        userMoved = true
        if focus == .detail {
            selectedField = min(selectedField + 1, max((detail?.fields.count ?? 0) - 1, 0))
        } else if selection < rowCount - 1 {
            select(selection + 1)
        }
    }

    /// True while the detail of the selected item is open (in place of the list).
    var isDetailOpen: Bool { focus == .detail }

    /// Opens the detail of the selected item and reads its plain values and TOTP code. The
    /// values load only here (Plan 6): a selection in the list reads no value. `reveal`
    /// selects that field, when the item has it.
    func openDetail(reveal: FieldKey? = nil) {
        guard let detail else { return }
        if !isDetailOpen {
            focus = .detail
            selectedField = 0
            loadPlainValues()
            reloadTOTP()
        }
        if let reveal, let index = detail.fields.firstIndex(where: { $0.field == reveal }) {
            selectedField = index
        }
    }

    /// Closes the detail: the values are forgotten and the TOTP timer stops.
    func closeDetail() {
        clearValues()
        focus = .list
        if selectedField != 0 { selectedField = 0 }
    }

    /// `→`: opens the detail.
    func focusDetail() {
        openDetail()
    }

    /// `←`: back to the list.
    func focusList() {
        closeDetail()
    }

    func selectField(_ index: Int) {
        guard let detail, detail.fields.indices.contains(index) else { return }
        openDetail()
        selectedField = index
    }

    // MARK: Actions

    /// Enter. No account: add one. All locked: unlock the selected account. A login with a
    /// target app (`canFill`) is filled from the list. Otherwise the `defaultCopyField` is
    /// copied, or the focus moves to the detail.
    func performDefaultAction() {
        switch state {
        case .noAccounts:
            onAddAccountRequested()
        case .allLocked(let accounts):
            if accounts.indices.contains(selection) { onUnlockRequested(accounts[selection]) }
        case .ready:
            guard let row = selectedRow else { return }
            if focus == .detail, let field = currentField {
                copy(field, of: row)
                return
            }
            if fill(.login) { return }
            if let field = defaultCopyField {
                copy(field, of: row)
            } else {
                focusDetail()
            }
        }
    }

    /// The field Enter copies from the list: a login's password (its username when the
    /// organization hides the password), a card's number. `nil`: Enter shows the detail.
    var defaultCopyField: FieldView? {
        guard let detail else { return nil }
        let keys: [FieldKey] = switch detail.row.kind {
        case .login: [.password, .username]
        case .card: [.cardNumber]
        default: []
        }
        for key in keys {
            if let field = detail.fields.first(where: { $0.field == key }), isCopyable(field) {
                return field
            }
        }
        return nil
    }

    /// The "N locked accounts" hint: the unlock window lets the user choose the account.
    func unlockLockedAccounts() {
        guard !lockedAccounts.isEmpty else { return }
        onUnlockRequested(nil)
    }

    /// A ⌘ shortcut. True when the panel used it (an item is selected).
    @discardableResult
    func handle(_ shortcut: PanelShortcut) -> Bool {
        guard let row = selectedRow else { return false }
        switch shortcut {
        case .copyPrimary:
            if let field = primaryField { copy(field, of: row) }
        case .copyUsername:
            if let field = detail?.fields.first(where: { $0.field == .username }) {
                copy(field, of: row)
            }
        case .copyTOTP:
            if row.hasTotp { onCopyTOTP(row.item) }
        case .largeType:
            if let field = targetField, !isHiddenByOrganization(field) {
                onLargeType(row.item, field.field)
            }
        case .openURL:
            if let index = urlIndex { onOpenURL(row.item, index) }
        case .toggleReveal:
            // In the list, ⌘R opens the detail on the main field: no value shows in a row.
            if !isDetailOpen { openDetail(reveal: primaryField?.field) }
            if let field = targetField, !isHiddenByOrganization(field) {
                onToggleReveal(row.item, field.field)
            }
        case .fillAndSubmit:
            fill(.loginAndSubmit)
        case .fillTOTP:
            if row.hasTotp { fill(.totp) }
        case .showDetails:
            openDetail()
        case .actions, .shortcuts, .unlock:
            return false
        }
        return true
    }

    private func copy(_ field: FieldView, of row: ItemRow) {
        guard isCopyable(field) else { return }
        onCopy(row.item, field.field)
    }

    /// The field the arrow keys selected in the detail, while the detail has the focus.
    private var currentField: FieldView? {
        guard focus == .detail, let fields = detail?.fields, fields.indices.contains(selectedField)
        else { return nil }
        return fields[selectedField]
    }

    /// The field of ⌘L and ⌘R: the selected field in the detail, else the main secret.
    private var targetField: FieldView? { currentField ?? primaryField }

    /// The password, or the main secret field of the item's type.
    private var primaryField: FieldView? {
        guard let detail else { return nil }
        let preferred: FieldKey? = switch detail.row.kind {
        case .login: .password
        case .card: .cardNumber
        case .sshKey: .sshPrivateKey
        case .secureNote: .notes
        default: nil
        }
        if let preferred, let field = detail.fields.first(where: { $0.field == preferred }) {
            return field
        }
        return detail.fields.first { $0.sensitivity != .plain }
    }

    /// The URL of ⌘O: the selected URL field, else the first URL.
    private var urlIndex: UInt32? {
        if case .uri(let index) = currentField?.field { return index }
        return detail?.uris.first?.index
    }

    // MARK: Field display

    /// True for a password-like field that the organization does not let the user see.
    func isHiddenByOrganization(_ field: FieldView) -> Bool {
        field.sensitivity == .password && detail?.viewPassword == false
    }

    func isCopyable(_ field: FieldView) -> Bool {
        field.copyable && !isHiddenByOrganization(field)
    }

    /// The text of a field: "Hidden by your organization", the value of a plain field
    /// (`unavailable` if it could not be read), a revealed secret, or the mask.
    func displayValue(for field: FieldView) -> String {
        if isHiddenByOrganization(field) { return String(localized: "Hidden by your organization") }
        if field.sensitivity == .plain { return plainValues[field.field] ?? Self.unavailable }
        return revealed[field.field] ?? Self.mask
    }

    // MARK: Footer

    var footerHints: [FooterHint] {
        let close = FooterHint(keys: "esc", title: String(localized: "Close"))
        switch state {
        case .noAccounts:
            return [FooterHint(keys: "↩", title: String(localized: "Add account")), close]
        case .allLocked:
            return [
                FooterHint(keys: "↑↓", title: String(localized: "Select")),
                FooterHint(keys: "↩", title: String(localized: "Unlock")), close,
            ]
        case .ready:
            guard let row = selectedRow else { return [close] }
            if canFill { return fillFooterHints(row: row) + commonHints(row: row) }
            let enter: String = if focus == .detail {
                String(localized: "Copy")
            } else {
                switch defaultCopyField?.field {
                case .password: String(localized: "Copy password")
                case .username: String(localized: "Copy username")
                case .cardNumber: String(localized: "Copy number")
                default: String(localized: "Show details")
                }
            }
            return [
                FooterHint(keys: "↩", title: enter),
                FooterHint(keys: "⌘C", title: String(localized: "Copy")),
            ] + commonHints(row: row)
        }
    }

    /// The hints after ↩ and ⌘C: the other copy keys, large type, URL, show/hide, the detail
    /// and Esc.
    private func commonHints(row: ItemRow) -> [FooterHint] {
        var hints: [FooterHint] = []
        if detail?.fields.contains(where: { $0.field == .username }) == true {
            hints.append(FooterHint(keys: "⇧⌘C", title: String(localized: "Copy username")))
        }
        if row.hasTotp {
            hints.append(FooterHint(keys: "⌥⌘C", title: String(localized: "Copy code")))
        }
        hints.append(FooterHint(keys: "⌘L", title: String(localized: "Large type")))
        if detail?.uris.isEmpty == false {
            hints.append(FooterHint(keys: "⌘O", title: String(localized: "Open URL")))
        }
        hints.append(FooterHint(keys: "⌘R", title: String(localized: "Show/Hide")))
        hints.append(focus == .list
            ? FooterHint(keys: "→", title: String(localized: "Details"))
            : FooterHint(keys: "←", title: String(localized: "List")))
        hints.append(FooterHint(keys: "esc", title: String(localized: "Close")))
        return hints
    }
}
