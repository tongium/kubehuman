class Kubehuman < Formula
  desc "Read-only Kubernetes desktop viewer for humans"
  homepage "https://github.com/tongium/kubehuman"
  url "https://github.com/tongium/kubehuman/archive/refs/tags/v0.3.3.tar.gz"
  sha256 "b5cb30930e4b8e54b7f9fb1368e03e4f4e47b66a681108aac45b0e3038834f37"
  license "Apache-2.0"
  head "https://github.com/tongium/kubehuman.git", branch: "main"

  bottle do
    root_url "https://github.com/tongium/kubehuman/releases/download/v0.3.3"
    sha256 cellar: :any_skip_relocation, arm64_sequoia: "fec76d8bc3c24a2b2677ee35d5dbaf3330ced14615897057fa29191442e2f985"
  end

  depends_on "rust" => :build
  depends_on :macos

  def install
    system "cargo", "install", *std_cargo_args(path: "crates/kubehuman")
    system "scripts/bundle-macos.sh", bin/"kubehuman", prefix
  end

  def caveats
    <<~EOS
      KubeHuman.app was installed to:
        #{opt_prefix}/KubeHuman.app

      To launch it from Launchpad, Spotlight or the Dock, link it into Applications:
        ln -sf #{opt_prefix}/KubeHuman.app ~/Applications/KubeHuman.app

      Or run it from a terminal:
        kubehuman
    EOS
  end

  test do
    assert_predicate bin/"kubehuman", :executable?
    assert_predicate prefix/"KubeHuman.app/Contents/MacOS/kubehuman", :executable?
    system "codesign", "--verify", prefix/"KubeHuman.app"
  end
end
