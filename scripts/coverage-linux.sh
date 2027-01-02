#!/bin/sh
# Measures the coverage of the crate inside the Linux container of the
# pre-push hook, with the current stable toolchain, like CI. Writes
# target/lcov.info.
set -eu

# The runs of all worktrees share the volumes, and cargo gives the test
# binaries of each the same names: two at once would run each other's tests.
# The lock is free again when the container ends.
exec 9>/usr/local/cargo/review-loop-coverage.lock
if ! flock --nonblock 9; then
	echo "another coverage run is under way; waiting for it" >&2
	flock 9
fi

rustup update stable >/dev/null 2>&1
rustup default stable >/dev/null
rustup component add llvm-tools-preview >/dev/null 2>&1
if ! cargo llvm-cov --version >/dev/null 2>&1; then
	cargo install cargo-llvm-cov --locked --quiet
fi
# Test binaries of earlier builds would add their stale line counts to the
# report, so measure from a clean build.
cargo llvm-cov clean
cargo llvm-cov --lcov --output-path target/lcov.info --quiet
