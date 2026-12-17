import AppKit
import Carbon.HIToolbox
import SwiftUI

/// A control that records a new global shortcut (the settings window, Task 11).
///
/// A click starts the recording. The next key press with a modifier is the new combo and
/// goes to `onRecord`, which registers it (`AppState.changeHotkey(to:)`). Esc without a
/// modifier stops the recording. A key without a modifier, or a combo that `onRecord`
/// refuses, shows a message under the control and the old combo stays.
struct HotKeyRecorder: View {
    let combo: KeyCombo
    let onRecord: (KeyCombo) throws(HotKeyError) -> Void
    /// The recording started (true) or stopped (false). The settings release the live
    /// shortcut while it records, so the current combo can be typed too.
    var onRecordingChanged: (Bool) -> Void = { _ in }
    /// A change stops a running recording (the owner ended it, for example when the app
    /// resigned active).
    var stopSignal = 0

    @State private var recording = false
    @State private var message: String?
    @State private var monitor: Any?

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Button(action: toggleRecording) {
                Text(recording ? String(localized: "Type a shortcut…") : combo.displayString)
                    .frame(minWidth: 120)
            }
            .accessibilityLabel(String(localized: "Shortcut"))
            .accessibilityValue(recording ? String(localized: "Recording") : combo.displayString)
            .accessibilityHint(String(localized: "Click, then press the new shortcut."))

            if let message {
                Text(message)
                    .font(.caption)
                    .foregroundStyle(Theme.danger)
            }
        }
        .onDisappear(perform: stopRecording)
        .onChange(of: stopSignal) { stopRecording() }
    }

    private func toggleRecording() {
        if recording { stopRecording() } else { startRecording() }
    }

    private func startRecording() {
        message = nil
        recording = true
        onRecordingChanged(true)
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            handle(event)
            return nil  // The key press only records: it does not reach the window.
        }
    }

    private func stopRecording() {
        let wasRecording = recording
        recording = false
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
        if wasRecording { onRecordingChanged(false) }
    }

    private func handle(_ event: NSEvent) {
        let candidate = KeyCombo(keyCode: UInt32(event.keyCode), modifiers: event.modifierFlags)
        if candidate.keyCode == UInt32(kVK_Escape), candidate.modifiers.isEmpty {
            stopRecording()
            return
        }
        guard candidate.isValid else {
            message = String(localized: "Use at least one modifier key: ⌃, ⌥, ⇧ or ⌘.")
            return
        }
        stopRecording()
        do {
            try onRecord(candidate)
            message = nil
        } catch {
            message = String(localized: "This shortcut is not available. The old shortcut still works.")
        }
    }
}
