cask "blueink" do
  version "2.2.1"
  sha256 "a56775eda0863774d955d2e3131cdd751f16dc520daf0a1e485d50c5c4d3b3d9"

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
