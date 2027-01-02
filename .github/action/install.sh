#!/usr/bin/env bash
# Downloads the rlp binary of a release for this runner, checks the signature
# of SHA256SUMS.txt against the release key that comes with the action and
# the checksum of the archive, and puts rlp on the PATH.
#
# VERSION: the release tag (v1.2.3), a major tag (v1) for its latest release,
# or empty for the latest release. ACTION_REPOSITORY is where the releases
# are.

set -euo pipefail

: "${ACTION_REPOSITORY:=udondan/review-loop}"
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
fingerprint=7B25F508D9CE8CD038695AC2F111A9BDD62F384A

# The tags of the releases, as git lists them. GitHub sometimes refuses a
# request that works a moment later, so it tries three times.
refs() {
	local attempt list
	for attempt in 1 2 3; do
		if list=$(git ls-remote --tags --refs "https://github.com/$ACTION_REPOSITORY" 'refs/tags/v*'); then
			printf '%s\n' "$list"
			return
		fi
		if [[ $attempt -lt 3 ]]; then
			echo "The release tags could not be listed; trying again." >&2
			sleep $((attempt * 5))
		fi
	done
	echo "::error::The release tags of $ACTION_REPOSITORY could not be listed." >&2
	return 1
}

# The release tags, newest first. They come from git and not from the API,
# whose rate limit the runner shares with the whole workflow.
releases() {
	refs |
		sed -n 's|^.*refs/tags/v\([0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\)$|\1|p' |
		sort -t. -k1,1nr -k2,2nr -k3,3nr | sed 's/^/v/'
}

# Runs curl with these arguments, up to three times while the connection
# fails, such as when it is reset. An HTTP error, with which curl ends with
# 22, is an answer. Older versions of curl have no --retry-all-errors.
request() {
	local attempt status
	for attempt in 1 2 3; do
		status=0
		curl --fail --location --silent --connect-timeout 20 "$@" || status=$?
		if [[ $status -eq 0 || $status -eq 22 || $attempt -eq 3 ]]; then
			return "$status"
		fi
		echo "The connection to GitHub failed; trying again." >&2
		sleep $((attempt * 5))
	done
}

# The newest of these tags whose release is published. A draft release
# already has its tag, but its files are not found yet. Fails if GitHub gives
# another answer or none: an older release would be the wrong one.
published() {
	local tag status code
	while read -r tag; do
		status=0
		code=$(request --head --retry 3 --max-time 60 --output /dev/null --write-out '%{http_code}' \
			"https://github.com/$ACTION_REPOSITORY/releases/download/$tag/SHA256SUMS.txt.asc") || status=$?
		if [[ $status -eq 0 ]]; then
			echo "$tag"
			return
		fi
		# A failed try before the answer leaves its own code, 000.
		if [[ $code != *404 ]]; then
			echo "::error::Could not check whether $tag of $ACTION_REPOSITORY is published." >&2
			return 1
		fi
	done
}

version=${VERSION:-}
if [[ -z $version || $version =~ ^v[0-9]+$ ]]; then
	tags=$(releases | awk -v major="$version" 'major == "" || index($0, major ".") == 1')
	version=$(published <<<"$tags")
fi
if [[ ! $version =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
	echo "::error::No release of $ACTION_REPOSITORY matches '${VERSION:-latest}'."
	exit 1
fi

case "${RUNNER_OS:-$(uname -s)}-${RUNNER_ARCH:-$(uname -m)}" in
Linux-X64 | Linux-x86_64) target=x86_64-unknown-linux-musl ;;
Linux-ARM64 | Linux-aarch64) target=aarch64-unknown-linux-musl ;;
macOS-X64 | Darwin-x86_64) target=x86_64-apple-darwin ;;
macOS-ARM64 | Darwin-arm64) target=aarch64-apple-darwin ;;
Windows-X64) target=x86_64-pc-windows-msvc ;;
*)
	echo "::error::There is no rlp binary for ${RUNNER_OS:-}-${RUNNER_ARCH:-}."
	exit 1
	;;
esac
extension=tar.gz
[[ $target == *windows* ]] && extension=zip
archive="rlp-${version#v}-$target.$extension"

dir=$(mktemp -d)
cd "$dir"
url="https://github.com/$ACTION_REPOSITORY/releases/download/$version"
for file in "$archive" SHA256SUMS.txt SHA256SUMS.txt.asc; do
	request --show-error --retry 3 --max-time 300 --output "$file" "$url/$file"
	# Some curl versions end with success on an HTTP error when they retry.
	if [[ ! -s $file ]]; then
		echo "::error::$file of $version could not be downloaded."
		exit 1
	fi
done

# Only the release key is in this keyring, and the signature must come from
# its primary key or one of its subkeys.
export GNUPGHOME="$dir/gnupg"
mkdir "$GNUPGHOME"
chmod 700 "$GNUPGHOME" 2>/dev/null || true # not on Windows
gpg --batch --quiet --import "$here/signing-key.asc"
status=$(gpg --batch --status-fd 1 --verify SHA256SUMS.txt.asc SHA256SUMS.txt 2>/dev/null || true)
if ! grep -Eq "^\[GNUPG:\] VALIDSIG .* $fingerprint\$" <<<"$status"; then
	echo "::error::The signature of SHA256SUMS.txt of $version is not valid."
	exit 1
fi

expected=$(awk -v name="$archive" '$2 == name { print $1 }' SHA256SUMS.txt)
if command -v sha256sum >/dev/null; then
	actual=$(sha256sum "$archive")
else
	actual=$(shasum -a 256 "$archive")
fi
if [[ -z $expected || ${actual%% *} != "$expected" ]]; then
	echo "::error::The checksum of $archive does not match SHA256SUMS.txt of $version."
	exit 1
fi

mkdir bin
if [[ $extension == zip ]]; then
	7z x -bd -obin "$archive" rlp.exe >/dev/null
else
	tar -xzf "$archive" -C bin rlp
fi
"$dir/bin/rlp" --version
bin=$dir/bin
# GITHUB_PATH takes Windows paths on Windows.
if command -v cygpath >/dev/null; then
	bin=$(cygpath --windows "$bin")
fi
echo "$bin" >>"${GITHUB_PATH:-/dev/null}"
