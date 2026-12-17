#!/usr/bin/env bash
# Prints the Homebrew formula for a release.
# Usage: homebrew-formula.sh <version> <directory with the archives>
set -euo pipefail

version=$1
dir=$2
base="https://github.com/udondan/review-loop/releases/download/v$version"

# Prints the url and sha256 lines of the archive for a target.
archive() {
	local file="rlp-$version-$1.tar.gz"
	local sum
	sum=$(sha256sum "$dir/$file" | cut -d' ' -f1)
	printf '      url "%s/%s"\n      sha256 "%s"\n' "$base" "$file" "$sum"
}

cat <<EOF
# typed: false
# frozen_string_literal: true

class ReviewLoop < Formula
  desc "Work through the findings of AI review bots on pull requests"
  homepage "https://github.com/udondan/review-loop"
  version "$version"
  license "Apache-2.0"

  on_macos do
    on_arm do
$(archive aarch64-apple-darwin)
    end
    on_intel do
$(archive x86_64-apple-darwin)
    end
  end

  on_linux do
    on_arm do
$(archive aarch64-unknown-linux-musl)
    end
    on_intel do
$(archive x86_64-unknown-linux-musl)
    end
  end

  def install
    bin.install "rlp"
  end

  # post_install runs with a temporary HOME and can't reach the agents, so
  # rlp updates its plugins by itself the first time the new version runs.
  def caveats
    <<~TEXT
      Install the plugin for Claude Code or Codex with:
        rlp plugin install claude
        rlp plugin install codex
      A newer rlp updates the installed plugins the first time it runs.
    TEXT
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/rlp --version")
  end
end
EOF
