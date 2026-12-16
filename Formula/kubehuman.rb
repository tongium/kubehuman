class Kubehuman < Formula
  desc "Kubernetes desktop viewer for humans, with guarded editing"
  homepage "https://github.com/tongium/kubehuman"
  url "https://github.com/tongium/kubehuman/archive/refs/tags/v0.3.4.tar.gz"
  sha256 "41b26e240b3bb56d7a9df6886c4e22fd01d2818b44b3f672640828fee01e4d50"
  license "Apache-2.0"
  head "https://github.com/tongium/kubehuman.git", branch: "main"

  bottle do
    root_url "https://github.com/tongium/kubehuman/releases/download/v0.3.4"
    sha256 cellar: :any_skip_relocation, arm64_sequoia: "9ac52029556541ded23788edcc00f6a5eaeddac5f1393c144712725f2afb15cf"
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
