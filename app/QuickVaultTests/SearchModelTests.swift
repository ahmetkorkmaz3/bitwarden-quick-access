import QuickVaultCore
import XCTest
@testable import QuickVault

@MainActor
final class SearchModelTests: XCTestCase {
    private let alice = FakeVault.account("a1", email: "alice@example.com", unlocked: true)
    private let bob = FakeVault.account("a2", email: "bob@example.com", unlocked: true)

    private func makeModel(accounts: [AccountView]) -> (FakeVault, AppState, SearchModel) {
        let vault = FakeVault(accounts: accounts)
        let state = AppState(vault: vault, settings: Settings())
        state.refreshAccounts()
        let model = SearchModel(appState: state)
        // Plan 6: an empty query shows only suggestions. A typed query lists every row.
        model.query = "item"
        return (vault, state, model)
    }

    private static func row(
        _ id: String, account: String = "a1", kind: ItemKind = .login, name: String? = nil,
        reprompt: Bool = false, totp: Bool = false
    ) -> ItemRow {
        ItemRow(
            item: ItemRef(accountId: account, cipherId: id), accountLabel: "\(account)@example.com",
            kind: kind, name: name ?? "Item \(id)", subtitle: "user-\(id)", firstHost: nil,
            favorite: false, reprompt: reprompt, hasTotp: totp, contextMatch: false)
    }

    private static func loginDetail(_ row: ItemRow, viewPassword: Bool = true) -> ItemDetail {
        ItemDetail(
            row: row, uris: [],
            fields: [
                FieldView(field: .username, label: "Username", sensitivity: .plain, copyable: true),
                FieldView(
                    field: .password, label: "Password", sensitivity: .password,
                    copyable: viewPassword),
                FieldView(field: .notes, label: "Notes", sensitivity: .secret, copyable: true),
            ],
            viewPassword: viewPassword)
    }

    func testTypingUpdatesRows() {
        let (vault, _, model) = makeModel(accounts: [alice])
        vault.rows = (0..<60).map { Self.row("\($0)") }

        model.query = "git"
        XCTAssertEqual(vault.searchQueries.last, "git")
        // Limit 50: the fake returns at most `limit` rows.
        XCTAssertEqual(model.rows.count, 50)

        vault.rows = [Self.row("x")]
        model.query = "gith"
        XCTAssertEqual(vault.searchQueries.last, "gith")
        XCTAssertEqual(model.rows, [Self.row("x")])
        XCTAssertEqual(model.selection, 0)
    }

    func testEmptyQueryShowsCoreOrder() {
        let (vault, _, model) = makeModel(accounts: [alice])
        // Plan 6: an empty query shows only the items that match the context, in core order.
        vault.rows = [Self.row("recent"), Self.row("other"), Self.row("frequent")]
        vault.contextMatches = ["recent", "frequent"]
        model.query = ""
        XCTAssertEqual(vault.searchQueries.last, "")
        XCTAssertEqual(model.rows.map(\.item.cipherId), ["recent", "frequent"])
    }

    func testArrowKeysMoveSelectionAndClamp() {
        let (vault, _, model) = makeModel(accounts: [alice])
        vault.rows = [Self.row("1"), Self.row("2"), Self.row("3")]
        model.refresh()
        XCTAssertEqual(model.selection, 0)

        model.moveUp()
        XCTAssertEqual(model.selection, 0)
        model.moveDown()
        model.moveDown()
        XCTAssertEqual(model.selection, 2)
        model.moveDown()
        XCTAssertEqual(model.selection, 2)
        model.moveUp()
        XCTAssertEqual(model.selection, 1)

        // A new query starts at the top again.
        model.query = "a"
        XCTAssertEqual(model.selection, 0)
    }

    func testSelectionLoadsDetail() {
        let (vault, _, model) = makeModel(accounts: [alice])
        let first = Self.row("1")
        let second = Self.row("2")
        vault.rows = [first, second]
        vault.details = [first.item: Self.loginDetail(first), second.item: Self.loginDetail(second)]

        model.refresh()
        XCTAssertEqual(model.detail, Self.loginDetail(first))

        model.moveDown()
        XCTAssertEqual(model.detail, Self.loginDetail(second))
        XCTAssertEqual(vault.itemRequests.last, second.item)

        // No rows: no detail.
        vault.rows = []
        model.query = "nothing"
        XCTAssertNil(model.detail)
    }

    func testSelectionChangeClearsRevealed() {
        let (vault, _, model) = makeModel(accounts: [alice])
        let first = Self.row("1")
        let second = Self.row("2")
        vault.rows = [first, second]
        vault.details = [first.item: Self.loginDetail(first), second.item: Self.loginDetail(second)]
        model.refresh()

        model.revealed[.password] = "test-value"
        model.moveDown()
        XCTAssertTrue(model.revealed.isEmpty)

        model.revealed[.password] = "test-value"
        model.panelDidHide()
        XCTAssertTrue(model.revealed.isEmpty)
    }

    func testNoAccountsState() {
        let (vault, _, model) = makeModel(accounts: [])
        vault.rows = [Self.row("1")]
        var addRequests = 0
        model.onAddAccountRequested = { addRequests += 1 }

        model.refresh()
        XCTAssertEqual(model.state, .noAccounts)
        XCTAssertTrue(model.rows.isEmpty)
        XCTAssertTrue(vault.searchQueries.isEmpty)

        model.performDefaultAction()
        XCTAssertEqual(addRequests, 1)
    }

    func testAllLockedShowsUnlockRow() {
        var lockedAlice = alice
        lockedAlice.unlocked = false
        var lockedBob = bob
        lockedBob.unlocked = false
        let (_, _, model) = makeModel(accounts: [lockedAlice, lockedBob])
        var unlockRequests: [AccountView?] = []
        model.onUnlockRequested = { unlockRequests.append($0) }

        model.refresh()
        XCTAssertEqual(model.state, .allLocked([lockedAlice, lockedBob]))
        XCTAssertTrue(model.rows.isEmpty)

        model.moveDown()
        XCTAssertEqual(model.selection, 1)
        model.performDefaultAction()
        XCTAssertEqual(unlockRequests, [lockedBob])
    }

    func testOneLockedOneOpenShowsRowsAndLockedHint() {
        var lockedBob = bob
        lockedBob.unlocked = false
        let (vault, _, model) = makeModel(accounts: [alice, lockedBob])
        vault.rows = [Self.row("1")]
        var unlockRequests: [AccountView?] = []
        model.onUnlockRequested = { unlockRequests.append($0) }

        model.refresh()
        XCTAssertEqual(model.state, .ready)
        XCTAssertEqual(model.rows, [Self.row("1")])
        XCTAssertEqual(model.lockedAccounts, [lockedBob])

        // The hint lets the unlock window choose the account.
        model.unlockLockedAccounts()
        XCTAssertEqual(unlockRequests, [nil])
    }

    func testAccountChangesUpdateState() {
        let (vault, state, model) = makeModel(accounts: [alice])
        vault.rows = [Self.row("1")]
        model.refresh()
        XCTAssertEqual(model.state, .ready)

        state.lockAll()
        XCTAssertEqual(model.state, .allLocked([vault.accountList[0]]))
        XCTAssertTrue(model.rows.isEmpty)
        XCTAssertNil(model.detail)
    }

    func testHiddenPasswordIsNotCopyable() throws {
        let (vault, _, model) = makeModel(accounts: [alice])
        let row = Self.row("1")
        vault.rows = [row]
        vault.details = [row.item: Self.loginDetail(row, viewPassword: false)]
        var copies: [FieldKey] = []
        model.onCopy = { _, field in copies.append(field) }
        model.refresh()

        let detail = try XCTUnwrap(model.detail)
        let password = try XCTUnwrap(detail.fields.first { $0.field == .password })
        XCTAssertFalse(model.isCopyable(password))
        XCTAssertEqual(model.displayValue(for: password), "Hidden by your organization")

        // ⇧⌘C does not copy it. Enter copies the username instead.
        XCTAssertTrue(model.handle(.copyPrimary))
        XCTAssertEqual(copies, [])
        model.performDefaultAction()
        XCTAssertEqual(copies, [.username])

        // The other fields stay copyable, and a hidden value shows the mask.
        let notes = try XCTUnwrap(detail.fields.first { $0.field == .notes })
        XCTAssertTrue(model.isCopyable(notes))
        XCTAssertEqual(model.displayValue(for: notes), SearchModel.mask)
    }

    func testDefaultActionAndShortcutsCallHooks() {
        let (vault, _, model) = makeModel(accounts: [alice])
        let login = Self.row("1", totp: true)
        let note = Self.row("2", kind: .secureNote)
        vault.rows = [login, note]
        vault.details = [
            login.item: Self.loginDetail(login),
            note.item: ItemDetail(
                row: note, uris: [],
                fields: [FieldView(field: .notes, label: "Notes", sensitivity: .secret, copyable: true)],
                viewPassword: true),
        ]
        var copies: [FieldKey] = []
        var totps = 0
        model.onCopy = { _, field in copies.append(field) }
        model.onCopyTOTP = { _ in totps += 1 }
        model.refresh()

        model.performDefaultAction()  // Login: copy the password.
        XCTAssertTrue(model.handle(.copyUsername))
        XCTAssertTrue(model.handle(.copyTOTP))
        XCTAssertEqual(copies, [.password, .username])
        XCTAssertEqual(totps, 1)

        model.moveDown()
        model.performDefaultAction()  // A note: focus the detail.
        XCTAssertEqual(model.focus, .detail)
        XCTAssertEqual(copies, [.password, .username])
        model.focusList()
        XCTAssertEqual(model.focus, .list)

        // A note has no username: ⌘C copies its main value, as in 1Password.
        XCTAssertTrue(model.handle(.copyUsername))
        XCTAssertEqual(copies, [.password, .username, .notes])
    }

    func testMultipleAccountsShowAccountLabel() {
        let (_, _, single) = makeModel(accounts: [alice])
        single.refresh()
        XCTAssertFalse(single.showsAccountLabel)

        let (_, _, multiple) = makeModel(accounts: [alice, bob])
        multiple.refresh()
        XCTAssertTrue(multiple.showsAccountLabel)
    }

    // MARK: R12: plain field values

    /// A login with a plain username, a password and a plain custom field.
    private func makePlainModel(
        values: [FieldKey: String]
    ) throws -> (FakeVault, SearchModel, ItemDetail) {
        let (vault, _, model) = makeModel(accounts: [alice])
        let row = Self.row("1")
        var detail = Self.loginDetail(row)
        detail.fields.append(
            FieldView(field: .custom(index: 0), label: "Floor", sensitivity: .plain, copyable: true))
        vault.rows = [row]
        vault.details = [row.item: detail]
        vault.fieldValues = [row.item: values]
        model.refresh()
        // Plan 6: values load only in the open detail.
        model.openDetail()
        return (vault, model, try XCTUnwrap(model.detail))
    }

    func testPlainFieldsShowValues() throws {
        let (vault, model, detail) = try makePlainModel(
            values: [.username: "user-1", .custom(index: 0): "4"])
        XCTAssertEqual(model.plainValues, [.username: "user-1", .custom(index: 0): "4"])
        XCTAssertEqual(model.displayValue(for: detail.fields[0]), "user-1")
        XCTAssertEqual(model.displayValue(for: detail.fields[3]), "4")
        let item = detail.row.item
        XCTAssertEqual(vault.revealRequests, [
            .init(item: item, field: .username, purpose: .display),
            .init(item: item, field: .custom(index: 0), purpose: .display),
        ])
    }

    func testSecretFieldsStayMasked() throws {
        let (vault, model, detail) = try makePlainModel(
            values: [.username: "user-1", .password: "test-secret", .notes: "test-note"])
        let password = try XCTUnwrap(detail.fields.first { $0.field == .password })
        let notes = try XCTUnwrap(detail.fields.first { $0.field == .notes })
        XCTAssertEqual(model.displayValue(for: password), SearchModel.mask)
        XCTAssertEqual(model.displayValue(for: notes), SearchModel.mask)
        XCTAssertFalse(vault.revealRequests.contains { $0.field == .password || $0.field == .notes })
        XCTAssertNil(model.plainValues[.password])
    }

    func testPlainRevealErrorShowsDashAndKeepsOthers() throws {
        // The username has no value: the fake throws for it.
        let (_, model, detail) = try makePlainModel(values: [.custom(index: 0): "4"])
        XCTAssertEqual(model.displayValue(for: detail.fields[0]), SearchModel.unavailable)
        XCTAssertEqual(model.displayValue(for: detail.fields[3]), "4")
        XCTAssertEqual(model.displayValue(for: detail.fields[1]), SearchModel.mask)
    }

    func testHideClearsPlainValues() throws {
        let (vault, model, _) = try makePlainModel(values: [.username: "user-1"])
        XCTAssertFalse(model.plainValues.isEmpty)
        model.panelDidHide()
        XCTAssertTrue(model.plainValues.isEmpty)
        XCTAssertTrue(model.revealed.isEmpty)

        // A selection change drops the values of the first item and loads the second's.
        let second = Self.row("2")
        vault.rows.append(second)
        vault.details[second.item] = Self.loginDetail(second)
        vault.fieldValues[second.item] = [.username: "user-2"]
        model.refresh()
        // Plan 6: values load only in the open detail.
        XCTAssertTrue(model.plainValues.isEmpty)
        model.openDetail()
        XCTAssertEqual(model.plainValues, [.username: "user-1"])
        model.closeDetail()
        model.moveDown()
        XCTAssertTrue(model.plainValues.isEmpty)
        model.openDetail()
        XCTAssertEqual(model.plainValues, [.username: "user-2"])
    }

    // MARK: R14: field labels

    func testFieldLabelsAreLocalizedByKey() {
        func label(_ key: FieldKey, _ core: String = "core label") -> String {
            FieldView(field: key, label: core, sensitivity: .plain, copyable: true).localizedLabel
        }
        XCTAssertEqual(label(.username), String(localized: "Username"))
        XCTAssertEqual(label(.password), String(localized: "Password"))
        XCTAssertEqual(label(.totp), String(localized: "Authenticator key"))
        XCTAssertEqual(label(.cardExpiry), String(localized: "Expiration"))
        XCTAssertEqual(label(.identityField(name: .firstName)), String(localized: "First name"))
        XCTAssertEqual(label(.identityField(name: .passportNumber)), String(localized: "Passport number"))
        XCTAssertEqual(label(.uri(index: 0)), String(localized: "Website"))
        XCTAssertEqual(label(.uri(index: 1)), String(localized: "Website \(2)"))
        XCTAssertEqual(label(.sshPublicKey), String(localized: "Public key"))
        // A custom field's name is user data: it stays as given.
        XCTAssertEqual(label(.custom(index: 0), "Kapı kodu"), "Kapı kodu")
        // English values (the tests run in English).
        XCTAssertEqual(label(.identityField(name: .postalCode)), "Postal code")
        XCTAssertEqual(label(.uri(index: 2)), "Website 3")
    }

    // MARK: Fix round 1

    func testHiddenPasswordEnterCopiesUsername() throws {
        let (vault, _, model) = makeModel(accounts: [alice])
        let row = Self.row("1")
        vault.rows = [row]
        vault.details = [row.item: Self.loginDetail(row, viewPassword: false)]
        var copies: [FieldKey] = []
        model.onCopy = { _, field in copies.append(field) }
        model.refresh()

        XCTAssertEqual(model.defaultCopyField?.field, .username)
        // Plan 6: the row hint takes the place of the footer.
        XCTAssertEqual(model.rowHint, "↩ " + String(localized: "Copy username"))
        model.performDefaultAction()
        XCTAssertEqual(copies, [.username])

        // A login that allows the password: Enter and the footer say "Copy password".
        vault.details = [row.item: Self.loginDetail(row)]
        model.refresh()
        XCTAssertEqual(model.rowHint, "↩ " + String(localized: "Copy password"))
        model.performDefaultAction()
        XCTAssertEqual(copies, [.username, .password])
    }

    func testItemLoadErrorShowsMessage() {
        let (vault, _, model) = makeModel(accounts: [alice])
        let good = Self.row("1")
        let bad = Self.row("2")
        vault.rows = [good, bad]
        vault.details = [good.item: Self.loginDetail(good)]  // `bad` throws.
        model.refresh()
        XCTAssertFalse(model.detailLoadFailed)

        model.moveDown()
        XCTAssertNil(model.detail)
        XCTAssertTrue(model.detailLoadFailed)

        model.moveUp()
        XCTAssertNotNil(model.detail)
        XCTAssertFalse(model.detailLoadFailed)
    }

    func testSameSelectedItemSkipsReload() {
        let (vault, _, model) = makeModel(accounts: [alice])
        let first = Self.row("1")
        vault.rows = [first]
        vault.details = [first.item: Self.loginDetail(first)]
        vault.fieldValues = [first.item: [.username: "user-1"]]
        model.refresh()
        let items = vault.itemRequests.count
        model.focusDetail()
        let reveals = vault.revealRequests.count
        model.revealed[.password] = "test-value"

        // The next keystroke keeps the same top row: nothing reloads. The focus goes back
        // to the list (R16).
        // Plan 6: going back to the list closes the detail, so the revealed value goes.
        model.query = "i"
        XCTAssertEqual(vault.itemRequests.count, items)
        XCTAssertEqual(vault.revealRequests.count, reveals)
        XCTAssertTrue(model.revealed.isEmpty)
        XCTAssertEqual(model.focus, .list)

        // Another top row loads and clears.
        let second = Self.row("2")
        vault.rows = [second]
        vault.details[second.item] = Self.loginDetail(second)
        model.query = "it"
        XCTAssertEqual(vault.itemRequests.last, second.item)
        XCTAssertTrue(model.revealed.isEmpty)
        XCTAssertEqual(model.focus, .list)
    }

    /// R16: any change of the query gives Enter and the arrows back to the list, also when
    /// the top row stays the same.
    func testQueryChangeMovesFocusToList() {
        let (vault, _, model) = makeModel(accounts: [alice])
        let first = Self.row("1")
        let second = Self.row("2")
        vault.rows = [first, second]
        vault.details = [first.item: Self.loginDetail(first), second.item: Self.loginDetail(second)]
        model.refresh()
        model.focusDetail()
        model.moveDown()
        XCTAssertEqual(model.focus, .detail)
        XCTAssertEqual(model.selectedField, 1)

        model.query = "i"
        XCTAssertEqual(model.focus, .list)
        XCTAssertEqual(model.selection, 0)
        // The arrows move the list again.
        model.moveDown()
        XCTAssertEqual(model.selection, 1)
    }

    /// A sync holds the vault (M-5): typing does not wait. The old rows stay, and the sync's
    /// `vaultDidChange()` runs the search of the new query.
    func testBusyVaultKeepsRowsAndRetries() {
        let (vault, _, model) = makeModel(accounts: [alice])
        vault.rows = [Self.row("old")]
        model.query = "o"
        XCTAssertEqual(model.rows, [Self.row("old")])

        vault.busy = true
        vault.rows = [Self.row("new")]
        model.query = "ne"
        XCTAssertEqual(model.rows, [Self.row("old")])
        XCTAssertEqual(vault.searchQueries.last, "o")

        vault.busy = false
        model.vaultDidChange()
        XCTAssertEqual(vault.searchQueries.last, "ne")
        XCTAssertEqual(model.rows, [Self.row("new")])
        XCTAssertEqual(model.selection, 0)
    }

    /// A busy vault without a later `vaultDidChange()` (a sync without changes, a login):
    /// the model tries the search again after a short delay, until the vault is free.
    func testBusyVaultRetriesAfterDelay() {
        let vault = FakeVault(accounts: [alice])
        let state = AppState(vault: vault, settings: Settings())
        state.refreshAccounts()
        let clock = ManualClock()
        let model = SearchModel(appState: state, clock: clock)
        // Plan 6: an empty query shows only suggestions. A typed query lists every row.
        model.query = "item"
        vault.rows = [Self.row("old")]
        model.refresh()

        vault.busy = true
        vault.rows = [Self.row("new")]
        model.query = "n"
        XCTAssertEqual(model.rows, [Self.row("old")])
        clock.advance(by: SearchModel.busyRetryDelay)
        XCTAssertEqual(model.rows, [Self.row("old")])

        vault.busy = false
        clock.advance(by: SearchModel.busyRetryDelay)
        XCTAssertEqual(vault.searchQueries.last, "n")
        XCTAssertEqual(model.rows, [Self.row("new")])
        XCTAssertEqual(clock.pendingCount, 0)
    }

    /// The code is read once per second, only while the panel shows an item with TOTP. No
    /// timer runs otherwise.
    func testTotpPollsOnlyWhileShown() {
        let vault = FakeVault(accounts: [alice])
        let state = AppState(vault: vault, settings: Settings())
        state.refreshAccounts()
        let clock = ManualClock()
        let model = SearchModel(appState: state, clock: clock)
        // Plan 6: an empty query shows only suggestions. A typed query lists every row.
        model.query = "item"
        let withCode = Self.row("1", totp: true)
        let without = Self.row("2")
        vault.rows = [withCode, without]
        vault.details = [
            withCode.item: Self.loginDetail(withCode), without.item: Self.loginDetail(without),
        ]
        vault.totpCodes[withCode.item] = TotpCode(code: "123456", secondsLeft: 20)

        // The panel is hidden: no call, no timer.
        model.refresh()
        XCTAssertTrue(vault.totpRequests.isEmpty)
        XCTAssertEqual(clock.pendingCount, 0)
        XCTAssertEqual(model.totp, .none)

        model.panelDidShow(target: nil)
        // Plan 6: values load only in the open detail.
        XCTAssertTrue(vault.totpRequests.isEmpty)
        model.openDetail()
        XCTAssertEqual(vault.totpRequests.count, 1)
        XCTAssertEqual(model.totp, .code(TotpCode(code: "123456", secondsLeft: 20)))
        vault.totpCodes[withCode.item] = TotpCode(code: "123456", secondsLeft: 19)
        clock.advance(by: .seconds(1))
        XCTAssertEqual(vault.totpRequests.count, 2)
        XCTAssertEqual(model.totp, .code(TotpCode(code: "123456", secondsLeft: 19)))
        clock.advance(by: .seconds(3))
        XCTAssertEqual(vault.totpRequests.count, 5)

        // An item without TOTP: the timer stops.
        model.closeDetail()
        model.moveDown()
        model.openDetail()
        XCTAssertEqual(model.totp, .none)
        XCTAssertEqual(clock.pendingCount, 0)
        clock.advance(by: .seconds(5))
        XCTAssertEqual(vault.totpRequests.count, 5)

        // Back to the item, then the panel hides: the timer stops and the code is dropped.
        model.closeDetail()
        model.moveUp()
        model.openDetail()
        XCTAssertEqual(vault.totpRequests.count, 6)
        model.panelDidHide()
        XCTAssertEqual(model.totp, .none)
        XCTAssertEqual(clock.pendingCount, 0)
        clock.advance(by: .seconds(5))
        XCTAssertEqual(vault.totpRequests.count, 6)
    }

    func testTotpRepromptStopsPolling() {
        let vault = FakeVault(accounts: [alice])
        let state = AppState(vault: vault, settings: Settings())
        state.refreshAccounts()
        let clock = ManualClock()
        let model = SearchModel(appState: state, clock: clock)
        // Plan 6: an empty query shows only suggestions. A typed query lists every row.
        model.query = "item"
        let first = Self.row("1", reprompt: true, totp: true)
        vault.rows = [first]
        vault.details = [first.item: Self.loginDetail(first)]
        vault.totpCodes[first.item] = TotpCode(code: "654321", secondsLeft: 5)
        vault.repromptItems = [first.item]

        model.panelDidShow(target: nil)
        // Plan 6: values load only in the open detail.
        model.openDetail()
        XCTAssertEqual(model.totp, .needsReprompt)
        XCTAssertEqual(clock.pendingCount, 0)

        // After a reprompt grant the code shows and the polling starts.
        vault.grant(accountId: "a1")
        model.reloadTOTP()
        XCTAssertEqual(model.totp, .code(TotpCode(code: "654321", secondsLeft: 5)))
        XCTAssertEqual(clock.pendingCount, 1)
    }

    func testLockDropsRevealedAndTotp() {
        let vault = FakeVault(accounts: [alice])
        let state = AppState(vault: vault, settings: Settings())
        state.refreshAccounts()
        let clock = ManualClock()
        let model = SearchModel(appState: state, clock: clock)
        // Plan 6: an empty query shows only suggestions. A typed query lists every row.
        model.query = "item"
        let first = Self.row("1", totp: true)
        vault.rows = [first]
        vault.details = [first.item: Self.loginDetail(first)]
        vault.totpCodes[first.item] = TotpCode(code: "123456", secondsLeft: 20)
        model.panelDidShow(target: nil)
        // Plan 6: values load only in the open detail.
        model.openDetail()
        model.revealed[.password] = "test-value"
        XCTAssertEqual(clock.pendingCount, 1)

        state.lockAll()
        XCTAssertTrue(model.revealed.isEmpty)
        XCTAssertEqual(model.totp, .none)
        XCTAssertEqual(clock.pendingCount, 0)
    }

    func testNoticeClearsAfterDelayAndOnHide() {
        let (_, state, _) = makeModel(accounts: [alice])
        let clock = ManualClock()
        let model = SearchModel(appState: state, clock: clock)
        // Plan 6: an empty query shows only suggestions. A typed query lists every row.
        model.query = "item"
        model.showNotice("A notice")
        XCTAssertEqual(model.notice, "A notice")
        clock.advance(by: SearchModel.noticeDuration)
        XCTAssertNil(model.notice)

        model.showNotice("A notice")
        model.panelDidHide()
        XCTAssertNil(model.notice)
        XCTAssertEqual(clock.pendingCount, 0)
    }

    func testKeystrokeCostWith10kRows() {
        let (vault, _, model) = makeModel(accounts: [alice])
        let all = (0..<10_000).map { Self.row("\($0)") }
        for row in all {
            vault.details[row.item] = Self.loginDetail(row)
            vault.fieldValues[row.item] = [.username: "user"]
        }
        // Each query gives another slice of 50, so each keystroke loads a new detail.
        vault.searchHandler = { query, limit in
            let start = (query.count * 50) % (all.count - Int(limit))
            return Array(all[start..<start + Int(limit)])
        }
        model.refresh()

        let runs = 100
        let clock = ContinuousClock()
        let elapsed = clock.measure {
            for run in 1...runs {
                model.query = String(repeating: "a", count: run)
            }
        }
        let average = elapsed / runs
        print("SearchModel keystroke cost: \(average) average over \(runs) runs")
        XCTAssertEqual(model.rows.count, 50)
        XCTAssertLessThan(average, .milliseconds(2), "average \(average)")
    }


    func testShortcutMapping() {
        XCTAssertEqual(PanelShortcut(characters: "c", modifiers: [.command]), .copyUsername)
        XCTAssertEqual(PanelShortcut(characters: "C", modifiers: [.command, .shift]), .copyPrimary)
        XCTAssertEqual(PanelShortcut(characters: "c", modifiers: [.command, .option]), .copyTOTP)
        XCTAssertEqual(PanelShortcut(characters: "l", modifiers: [.command]), .largeType)
        XCTAssertEqual(PanelShortcut(characters: "o", modifiers: [.command]), .openURL)
        XCTAssertEqual(PanelShortcut(characters: "r", modifiers: [.command]), .toggleReveal)
        XCTAssertNil(PanelShortcut(characters: "c", modifiers: []))
        XCTAssertNil(PanelShortcut(characters: "x", modifiers: [.command]))
        XCTAssertNil(PanelShortcut(characters: "c", modifiers: [.command, .control]))
    }
}

// MARK: Context (Plan 4 Task 3)

extension SearchModelTests {
    private static let safari = FillTarget(
        pid: 5151, bundleId: "com.apple.Safari", appName: "Safari", browser: .safari)
    private static let page = URL(string: "https://github.com/login")!

    private func makeShownModel() -> (FakeVault, SearchModel, ManualClock) {
        let vault = FakeVault(accounts: [alice])
        let state = AppState(vault: vault, settings: Settings())
        state.refreshAccounts()
        let clock = ManualClock()
        let model = SearchModel(appState: state, clock: clock)
        vault.rows = [Self.row("other"), Self.row("github")]
        // Plan 6: an empty query shows only suggestions. Both items match the app.
        vault.contextMatches = ["other", "github"]
        model.panelDidShow(target: Self.safari)
        return (vault, model, clock)
    }

    /// The query is empty, the selection is 0 and no arrow was pressed: the page URL
    /// searches again, and the matching item moves to the top.
    func testPageURLReordersWhenUntouched() {
        let (vault, model, _) = makeShownModel()
        XCTAssertEqual(
            vault.searchContexts.last,
            SearchContext(url: nil, appBundleId: "com.apple.Safari", appName: "Safari"))
        XCTAssertEqual(model.rows.map(\.item.cipherId), ["other", "github"])

        vault.contextMatches = ["github"]
        model.pageURLDidLoad(Self.page, for: Self.safari)
        XCTAssertEqual(
            vault.searchContexts.last,
            SearchContext(
                url: "https://github.com/login", appBundleId: "com.apple.Safari", appName: "Safari"))
        // Plan 6: only the item that matches the page stays as a suggestion.
        XCTAssertEqual(model.rows.map(\.item.cipherId), ["github"])
        XCTAssertTrue(model.rows[0].contextMatch)
        XCTAssertEqual(model.selection, 0)
        XCTAssertEqual(model.pageURL, Self.page)
    }

    /// The user typed or moved the selection: the URL only updates the context. The rows
    /// and the selection stay. The next search carries the URL.
    func testPageURLDoesNotMoveUserSelection() {
        // An arrow key.
        do {
            let (vault, model, _) = makeShownModel()
            model.moveDown()
            vault.contextMatches = ["github"]
            let searches = vault.searchContexts.count
            model.pageURLDidLoad(Self.page, for: Self.safari)
            XCTAssertEqual(vault.searchContexts.count, searches)
            XCTAssertEqual(model.rows.map(\.item.cipherId), ["other", "github"])
            XCTAssertEqual(model.selection, 1)
            XCTAssertEqual(model.pageURL, Self.page)
        }
        // Typing, also when the query is empty again.
        do {
            let (vault, model, _) = makeShownModel()
            model.query = "g"
            model.query = ""
            vault.contextMatches = ["github"]
            let searches = vault.searchContexts.count
            model.pageURLDidLoad(Self.page, for: Self.safari)
            XCTAssertEqual(vault.searchContexts.count, searches)
            XCTAssertEqual(model.rows.map(\.item.cipherId), ["other", "github"])

            model.query = "gi"
            XCTAssertEqual(vault.searchContexts.last??.url, "https://github.com/login")
        }
    }

    /// A URL of an earlier show (another target, or the panel hid) is ignored.
    func testPageURLOfOldTargetIsIgnored() {
        let (vault, model, _) = makeShownModel()
        let chrome = FillTarget(
            pid: 6161, bundleId: "com.google.Chrome", appName: "Google Chrome", browser: .chromium)
        let searches = vault.searchContexts.count
        model.pageURLDidLoad(Self.page, for: chrome)
        XCTAssertNil(model.pageURL)
        XCTAssertEqual(vault.searchContexts.count, searches)

        model.panelDidHide()
        XCTAssertNil(model.target)
        model.pageURLDidLoad(Self.page, for: Self.safari)
        XCTAssertNil(model.pageURL)
        XCTAssertEqual(vault.searchContexts.count, searches)
    }

    /// The busy-vault retry does not run after the panel hid (ruling R6): it would load the
    /// detail and the plain values of a hidden panel.
    func testPanelDidHideCancelsBusyRetry() {
        let (vault, model, clock) = makeShownModel()
        vault.busy = true
        model.query = "n"
        XCTAssertTrue(model.pendingSearch)
        XCTAssertGreaterThan(clock.pendingCount, 0)

        model.panelDidHide()
        XCTAssertEqual(clock.pendingCount, 0)
        XCTAssertFalse(model.pendingSearch)
        vault.busy = false
        let searches = vault.searchQueries.count
        clock.advance(by: SearchModel.busyRetryDelay)
        XCTAssertEqual(vault.searchQueries.count, searches)
    }
}

// MARK: Fill (Plan 4 Task 5)

extension SearchModelTests {
    private static let fillTarget = FillTarget(
        pid: 777, bundleId: "com.example.app", appName: "Example", browser: nil)

    private struct FillRequest: Equatable {
        let item: ItemRef
        let mode: FillMode
        let target: FillTarget
    }

    /// A model with a login (with TOTP), a login without TOTP and a card.
    private func makeFillModel(
        target: FillTarget?
    ) -> (SearchModel, [ItemRow], () -> [FillRequest], () -> [FieldKey]) {
        let (vault, _, model) = makeModel(accounts: [alice])
        let login = Self.row("1", totp: true)
        let plain = Self.row("2")
        let card = Self.row("3", kind: .card)
        vault.rows = [login, plain, card]
        vault.details = [
            login.item: Self.loginDetail(login),
            plain.item: Self.loginDetail(plain),
            card.item: ItemDetail(
                row: card, uris: [],
                fields: [FieldView(field: .cardNumber, label: "Number", sensitivity: .secret, copyable: true)],
                viewPassword: true),
        ]
        var fills: [FillRequest] = []
        var copies: [FieldKey] = []
        model.onFill = { fills.append(FillRequest(item: $0, mode: $1, target: $2)) }
        model.onCopy = { _, field in copies.append(field) }
        model.panelDidShow(target: target)
        return (model, [login, plain, card], { fills }, { copies })
    }

    func testEnterFillsWhenTargetExists() {
        let (model, rows, fills, copies) = makeFillModel(target: Self.fillTarget)
        XCTAssertTrue(model.canFill)

        model.performDefaultAction()

        XCTAssertEqual(fills(), [FillRequest(item: rows[0].item, mode: .login, target: Self.fillTarget)])
        XCTAssertEqual(copies(), [])

        // A card: Enter copies, as before.
        model.moveDown()
        model.moveDown()
        XCTAssertFalse(model.canFill)
        model.performDefaultAction()
        XCTAssertEqual(fills().count, 1)
        XCTAssertEqual(copies(), [.cardNumber])

        // The detail has the focus: Enter copies the selected field.
        model.moveUp()
        model.moveUp()
        model.focusDetail()
        model.performDefaultAction()
        XCTAssertEqual(fills().count, 1)
        XCTAssertEqual(copies(), [.cardNumber, .username])

        // No target (QuickVault itself was front): Enter copies the password.
        let (noTarget, _, noFills, noCopies) = makeFillModel(target: nil)
        XCTAssertFalse(noTarget.canFill)
        noTarget.performDefaultAction()
        XCTAssertEqual(noFills(), [])
        XCTAssertEqual(noCopies(), [.password])
    }

    func testFillShortcuts() {
        XCTAssertEqual(PanelShortcut(characters: "\r", modifiers: [.command]), .fillAndSubmit)
        XCTAssertEqual(PanelShortcut(characters: "\r", modifiers: [.option]), .fillTOTP)
        XCTAssertEqual(PanelShortcut(characters: "\u{3}", modifiers: [.command]), .fillAndSubmit)
        XCTAssertNil(PanelShortcut(characters: "\r", modifiers: []))
        XCTAssertNil(PanelShortcut(characters: "\r", modifiers: [.command, .option]))

        let (model, rows, fills, copies) = makeFillModel(target: Self.fillTarget)
        XCTAssertTrue(model.handle(.fillAndSubmit))
        XCTAssertTrue(model.handle(.fillTOTP))
        XCTAssertEqual(fills(), [
            FillRequest(item: rows[0].item, mode: .loginAndSubmit, target: Self.fillTarget),
            FillRequest(item: rows[0].item, mode: .totp, target: Self.fillTarget),
        ])

        // ⌥↩ on a row without TOTP does nothing.
        model.moveDown()
        model.handle(.fillTOTP)
        XCTAssertEqual(fills().count, 2)
        XCTAssertEqual(copies(), [])

        // No target: the fill shortcuts do nothing.
        let (noTarget, _, noFills, noCopies) = makeFillModel(target: nil)
        noTarget.handle(.fillAndSubmit)
        noTarget.handle(.fillTOTP)
        XCTAssertEqual(noFills(), [])
        XCTAssertEqual(noCopies(), [])
    }

    // Plan 6: the action menu and the row hint take the place of the footer hints.
    func testRowHintInFillModeSaysFill() {
        let (model, _, _, _) = makeFillModel(target: Self.fillTarget)
        XCTAssertEqual(model.rowHint, "↩ " + String(localized: "Fill"))
        XCTAssertEqual(Array(model.actions.prefix(4)).map(\.keys), ["↩", "⌘↩", "⌥↩", "⇧⌘C"])
        XCTAssertEqual(model.actions[3].title, String(localized: "Copy password"))

        // No TOTP: no code action.
        model.moveDown()
        XCTAssertFalse(model.actions.contains { $0.keys == "⌥↩" })
        XCTAssertTrue(model.actions.contains { $0.keys == "⌘↩" })

        // No target: Enter copies, no fill action.
        let (noTarget, _, _, _) = makeFillModel(target: nil)
        XCTAssertEqual(noTarget.rowHint, "↩ " + String(localized: "Copy password"))
        XCTAssertFalse(noTarget.actions.contains { $0.keys == "⌘↩" })
    }

    /// A notice with a button stays until the panel hides.
    func testNoticeWithActionStaysUntilHide() {
        let (_, state, _) = makeModel(accounts: [alice])
        let clock = ManualClock()
        let model = SearchModel(appState: state, clock: clock)
        // Plan 6: an empty query shows only suggestions. A typed query lists every row.
        model.query = "item"
        model.panelDidShow(target: nil)
        var performed = 0
        model.showNotice("Message", action: NoticeAction(title: "Button") { performed += 1 })

        clock.advance(by: .seconds(30))
        XCTAssertEqual(model.notice, "Message")
        model.noticeAction?.perform()
        XCTAssertEqual(performed, 1)

        model.panelDidHide()
        XCTAssertNil(model.notice)
        XCTAssertNil(model.noticeAction)
    }
}
