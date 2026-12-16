import SwiftUI

/// The app entry point. QuickVault is a menu bar app (`LSUIElement`): it has no main
/// window and no Dock icon. `AppDelegate` builds the status item; the panel, the login
/// and unlock windows and the settings window come from later tasks.
@main
struct QuickVaultApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate

    var body: some Scene {
        // `SwiftUI.Settings`: the module's own `Settings` type holds the user's settings.
        // The settings window is Task 11; until then this scene is empty.
        SwiftUI.Settings {
            EmptyView()
        }
    }
}
