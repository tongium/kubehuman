class Kubehuman < Formula
  desc "Read-only Kubernetes desktop viewer for humans"
  homepage "https://github.com/tongium/kubehuman"
  url "https://github.com/tongium/kubehuman/archive/refs/tags/v0.1.7.tar.gz"
  sha256 "98ac7330929a4c0b11ded86f598c670142d25fbd80f20231c9c43c6528a3b74b"
  license "Apache-2.0"
  head "https://github.com/tongium/kubehuman.git", branch: "main"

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
