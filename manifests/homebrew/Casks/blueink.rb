cask "blueink" do
  version "2.1.2"
  sha256 "645e85f25db8fc85ee790b3bb30acada2291b91fcf70dcfc4296c836c1c172ec"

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
