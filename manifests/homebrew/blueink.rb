class Blueink < Formula
  desc "Send files, folders, and clipboard text across your devices — CLI and blind relay"
  homepage "https://blueink.redlineseal.com"
  version "2.1.0"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/productiveanas/blueink/releases/download/v2.1.0/blueink-cli-macos-arm64"
      sha256 "PENDING_RELEASE_SHA256_MACOS_CLI"
    end
  end

  on_linux do
    on_intel do
      url "https://github.com/productiveanas/blueink/releases/download/v2.1.0/blueink-cli-linux-x64"
      sha256 "PENDING_RELEASE_SHA256_LINUX_CLI"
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
