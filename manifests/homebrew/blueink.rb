class Blueink < Formula
  desc "Send files, folders, and clipboard text across your devices â€” CLI and blind relay"
  homepage "https://blueink.redlineseal.com"
  version "2.2.0"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/productiveanas/blueink/releases/download/v2.2.0/blueink-cli-macos-arm64"
      sha256 "bfbc1321a07abec05b50659d02f338ec22663c74501c6037b1676a9b54f19944"
    end
  end

  on_linux do
    on_intel do
      url "https://github.com/productiveanas/blueink/releases/download/v2.2.0/blueink-cli-linux-x64"
      sha256 "8549bb271b1afcb6d544edc138f75c0a5a8225fdef91c28d330bed0ff09bbee1"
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
