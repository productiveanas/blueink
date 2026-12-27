cask "blueink" do
  version "2.1.0"
  sha256 "PENDING_RELEASE_SHA256_MACOS_DMG"

  url "https://github.com/productiveanas/blueink/releases/download/v#{version}/BlueInk_#{version}_aarch64.dmg"
  name "BlueInk"
  desc "Local-first file, folder, and clipboard sharing across devices"
  homepage "https://blueink.redlineseal.com"

  depends_on macos: ">= :sonoma"
  depends_on arch: :arm64

  app "BlueInk.app"

  zap trash: [
    "~/.blueink",
    "~/Library/Application Support/dev.blueink.desktop",
    "~/Library/Preferences/dev.blueink.desktop.plist",
  ]
end
