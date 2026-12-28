class Blueink < Formula
  desc "Send files, folders, and clipboard text across your devices â€” CLI and blind relay"
  homepage "https://blueink.redlineseal.com"
  version "2.2.1"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/productiveanas/blueink/releases/download/v2.2.1/blueink-cli-macos-arm64"
      sha256 "3f0db462b50efc80cfd8f0a762575edf8d01068baf56a71589057038e4f9a8b8"
    end
  end

  on_linux do
    on_intel do
      url "https://github.com/productiveanas/blueink/releases/download/v2.2.1/blueink-cli-linux-x64"
      sha256 "806bcae2441cb23712c2cd0b3f81110e04c03482b3c6acf3d439698630b74bc9"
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
