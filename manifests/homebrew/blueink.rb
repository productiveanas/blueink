class Blueink < Formula
  desc "Send files, folders, and clipboard text across your devices â€” CLI and blind relay"
  homepage "https://blueink.redlineseal.com"
  version "2.2.0"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/productiveanas/blueink/releases/download/v2.2.0/blueink-cli-macos-arm64"
      sha256 "70965fbfbbb78056cbacaf5f6ce415f93ff9e41f560a12b1994520dd2991effd"
    end
  end

  on_linux do
    on_intel do
      url "https://github.com/productiveanas/blueink/releases/download/v2.2.0/blueink-cli-linux-x64"
      sha256 "efd3726e5be9590582ea320217e1fcf61b23814cfebd7832adc2e59b1c5be32e"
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
