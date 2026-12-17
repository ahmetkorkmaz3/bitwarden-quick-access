cask "quickvault" do
  version "0.2.0"
  sha256 "748d962ca0e6fccd492de4129e9f1267f8460c506317424b971f5b9083d9546b"

  url "https://github.com/ahmetkorkmaz3/bitwarden-quick-access/releases/download/v#{version}/QuickVault-#{version}.dmg"
  name "QuickVault"
  desc "Quick Access search and fill for Bitwarden vaults"
  homepage "https://github.com/ahmetkorkmaz3/bitwarden-quick-access"

  auto_updates true
  depends_on macos: :sonoma

  app "QuickVault.app"

  zap trash: [
    "~/Library/Application Support/QuickVault",
    "~/Library/Preferences/org.quickvault.QuickVault.plist",
  ]

  caveats <<~EOS
    The app has a self-signed certificate. Apple did not notarize it.
    At the first start, macOS can block the app.
    To open it, go to System Settings > Privacy & Security and click "Open Anyway".
    Then give the app the Accessibility permission.
  EOS
end
