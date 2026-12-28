class Kubehuman < Formula
  desc "Kubernetes desktop viewer for humans, with guarded editing"
  homepage "https://github.com/tongium/kubehuman"
  url "https://github.com/tongium/kubehuman/archive/refs/tags/v0.7.0.tar.gz"
  sha256 "1886bcc70193f4362b889edac7901dd3c84e0b6aa17537f934aca1f396431d77"
  license "Apache-2.0"
  head "https://github.com/tongium/kubehuman.git", branch: "main"

  bottle do
    root_url "https://github.com/tongium/kubehuman/releases/download/v0.7.0"
    sha256 cellar: :any_skip_relocation, arm64_sequoia: "5e4d17800dc963d1b5a717eb4775a110da3caef1351637601076f37f5968d7de"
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
