class Blueink < Formula
  desc "Send files, folders, and clipboard text across your devices — CLI and blind relay"
  homepage "https://blueink.redlineseal.com"
  version "2.1.2"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/productiveanas/blueink/releases/download/v2.1.2/blueink-cli-macos-arm64"
      sha256 "32531a3116a22d6ad4d52edfa5ae933679561877da494a55a339f0cec7458a35"
    end
  end

  on_linux do
    on_intel do
      url "https://github.com/productiveanas/blueink/releases/download/v2.1.2/blueink-cli-linux-x64"
      sha256 "e6b06dc266e21964cffd80adfe6778f7f6b2cfbe92f5248dd0fa403fe4e98914"
    end
  end

  def install
    binary = Dir["blueink-cli-*"].first || "blueink"
    bin.install binary => "blueink"
  end

  test do
    assert_match "blueink #{version}", shell_output("#{bin}/blueink --version")
  end
end
