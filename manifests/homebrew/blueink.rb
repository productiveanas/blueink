class Blueink < Formula
  desc "Send files, folders, and clipboard text across your devices — CLI and blind relay"
  homepage "https://blueink.redlineseal.com"
  version "2.1.2"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/productiveanas/blueink/releases/download/v2.1.2/blueink-cli-macos-arm64"
      sha256 "6329a94119791eff179d2a81c5c2adf57a63025e94b0d07064cbdb0e8d46ab5d"
    end
  end

  on_linux do
    on_intel do
      url "https://github.com/productiveanas/blueink/releases/download/v2.1.2/blueink-cli-linux-x64"
      sha256 "e2b3ce02b39df461d226bc6ff6c4e079630f3b5032f03ebbb5229e43db9e0452"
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
