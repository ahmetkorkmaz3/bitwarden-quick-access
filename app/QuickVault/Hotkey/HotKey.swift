import Carbon.HIToolbox
import Foundation
import os

/// The errors of a global shortcut registration.
enum HotKeyError: Error, Equatable, Sendable {
    /// The combo has no modifier (`KeyCombo.isValid` is `false`).
    case invalidCombo
    /// Carbon `RegisterEventHotKey` refused the combo, for example
    /// `eventHotKeyExistsErr` (-9878) when it is already registered.
    case registrationFailed(OSStatus)
}

/// A global shortcut, registered with Carbon `RegisterEventHotKey`.
///
/// Carbon hot keys need no Accessibility permission: the system sends only this combo to
/// the app, not the other key presses. The registration lasts as long as the object.
/// `handler` runs on the main actor.
@MainActor
final class HotKey {
    let combo: KeyCombo
    private let id: UInt32
    /// Released in `deinit`, which is not isolated. Only `init` and `deinit` touch it.
    private nonisolated(unsafe) let ref: EventHotKeyRef

    init(combo: KeyCombo, handler: @escaping @MainActor @Sendable () -> Void) throws(HotKeyError) {
        guard combo.isValid else { throw .invalidCombo }
        HotKeyEvents.installHandlerOnce()

        let id = HotKeyEvents.nextID()
        var ref: EventHotKeyRef?
        let status = RegisterEventHotKey(
            combo.keyCode, combo.carbonModifiers,
            EventHotKeyID(signature: HotKeyEvents.signature, id: id),
            GetApplicationEventTarget(), 0, &ref)
        guard status == noErr, let ref else { throw .registrationFailed(status) }

        self.combo = combo
        self.id = id
        self.ref = ref
        HotKeyEvents.setHandler(handler, for: id)
    }

    /// `deinit` is not isolated, but it calls Carbon (`UnregisterEventHotKey`), which
    /// belongs on the main thread. This is safe because the only owner, `AppState`, is
    /// main-actor isolated: the last reference goes away on the main thread. (The handler
    /// table has its own lock.)
    deinit {
        UnregisterEventHotKey(ref)
        HotKeyEvents.setHandler(nil, for: id)
    }
}

/// The one Carbon event handler of the app and the handlers of the registered hot keys.
///
/// Carbon calls a C function pointer, which cannot capture context: the handlers live in
/// this table, by hot key id. The table has a lock because `HotKey.deinit` is not
/// isolated. Carbon sends the event on the main thread (the application event target).
private enum HotKeyEvents {
    typealias Handler = @MainActor @Sendable () -> Void

    /// `'QVHK'`.
    static let signature: OSType = 0x5156_484B

    private struct Table {
        var installed = false
        var lastID: UInt32 = 0
        var handlers: [UInt32: Handler] = [:]
    }

    private static let table = OSAllocatedUnfairLock(initialState: Table())

    static func nextID() -> UInt32 {
        table.withLock { table in
            table.lastID &+= 1
            return table.lastID
        }
    }

    static func setHandler(_ handler: Handler?, for id: UInt32) {
        table.withLock { $0.handlers[id] = handler }
    }

    @MainActor
    static func installHandlerOnce() {
        let alreadyInstalled = table.withLock { table in
            defer { table.installed = true }
            return table.installed
        }
        guard !alreadyInstalled else { return }

        var spec = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
        let status = InstallEventHandler(GetApplicationEventTarget(), { _, event, _ in
            HotKeyEvents.handle(event)
        }, 1, &spec, nil, nil)
        if status != noErr {
            table.withLock { $0.installed = false }
            Logger(subsystem: "org.quickvault.QuickVault", category: "hotkey")
                .error("InstallEventHandler failed: \(status, privacy: .public)")
        }
    }

    private static func handle(_ event: EventRef?) -> OSStatus {
        guard let event else { return OSStatus(eventNotHandledErr) }
        var hotKeyID = EventHotKeyID()
        let status = GetEventParameter(
            event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID), nil,
            MemoryLayout<EventHotKeyID>.size, nil, &hotKeyID)
        let id = hotKeyID.id
        guard status == noErr, hotKeyID.signature == signature,
              let handler = table.withLock({ $0.handlers[id] })
        else { return OSStatus(eventNotHandledErr) }

        if Thread.isMainThread {
            // Run it now: the panel opens in the same turn of the run loop as the key press.
            MainActor.assumeIsolated { handler() }
        } else {
            Task { @MainActor in handler() }
        }
        return noErr
    }
}
