class Kubehuman < Formula
  desc "Kubernetes desktop viewer for humans, with guarded editing"
  homepage "https://github.com/tongium/kubehuman"
  url "https://github.com/tongium/kubehuman/archive/refs/tags/v0.6.0.tar.gz"
  sha256 "9be2bc6d76c4d0a11fff51cfa869b19abce9185871c5a097969046bc02d9325e"
  license "Apache-2.0"
  head "https://github.com/tongium/kubehuman.git", branch: "main"

  bottle do
    root_url "https://github.com/tongium/kubehuman/releases/download/v0.6.0"
    sha256 cellar: :any_skip_relocation, arm64_sequoia: "3d4f95a787ea348828d139a377e5e16b7bc0adea407d301427c5036b28fdb92e"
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
