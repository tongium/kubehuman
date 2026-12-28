class Kubehuman < Formula
  desc "Kubernetes desktop viewer for humans, with guarded editing"
  homepage "https://github.com/tongium/kubehuman"
  url "https://github.com/tongium/kubehuman/archive/refs/tags/v0.8.0.tar.gz"
  sha256 "1f0bcd8fdf985e5076a67940bb805606b9a0845f9f819702ade4a0532e96ece9"
  license "Apache-2.0"
  head "https://github.com/tongium/kubehuman.git", branch: "main"

  bottle do
    root_url "https://github.com/tongium/kubehuman/releases/download/v0.8.0"
    sha256 cellar: :any_skip_relocation, arm64_sequoia: "669259602cc77724f839e7857cb3b682c2259d62893a92ddabf0894f23b964fa"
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
