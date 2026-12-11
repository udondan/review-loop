#!/usr/bin/env bash
# Publishes the crate unless its version is on crates.io already, so a rerun
# of the release workflow does not fail on it.
set -euo pipefail

crate=review-loop
version=$(cargo metadata --no-deps --format-version 1 |
	jq -r --arg c "$crate" '.packages[] | select(.name == $c) | .version')

# The sparse index path of a name with four or more characters, see
# https://doc.rust-lang.org/cargo/reference/registry-index.html#index-files
if curl -fsS "https://index.crates.io/${crate:0:2}/${crate:2:2}/$crate" 2>/dev/null |
	jq -e --arg v "$version" 'select(.vers == $v)' >/dev/null; then
	echo "$crate $version is on crates.io already"
	exit 0
fi
cargo publish --locked
