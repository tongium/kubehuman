class Kubehuman < Formula
  desc "Read-only Kubernetes desktop viewer for humans"
  homepage "https://github.com/tongium/kubehuman"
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
      kubehuman.app was installed to:
        #{opt_prefix}/kubehuman.app

      To launch it from Launchpad, Spotlight or the Dock, link it into Applications:
        ln -sf #{opt_prefix}/kubehuman.app ~/Applications/kubehuman.app

      Or run it from a terminal:
        kubehuman
    EOS
  end

  test do
    assert_predicate bin/"kubehuman", :executable?
    assert_predicate prefix/"kubehuman.app/Contents/MacOS/kubehuman", :executable?
    system "codesign", "--verify", prefix/"kubehuman.app"
  end
end
