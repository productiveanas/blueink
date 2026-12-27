class Blueink < Formula
  desc "Send files, folders, and clipboard text across your devices — CLI and blind relay"
  homepage "https://blueink.redlineseal.com"
  version "2.1.0"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/productiveanas/blueink/releases/download/v2.1.0/blueink-cli-macos-arm64"
      sha256 "d2f0f9595e73cab5e79d78749b20cde2210afdcbbe59cd598aac0f97524e838f"
    end
  end

  on_linux do
    on_intel do
      url "https://github.com/productiveanas/blueink/releases/download/v2.1.0/blueink-cli-linux-x64"
      sha256 "76bcc5c9b124f2ca7e4a4c85dec76bed3fe808f863f6360ad97d615b185ca5cb"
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
