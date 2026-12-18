#!/usr/bin/env bash
# Tests which pull requests gate.sh checks for an event and with which
# arguments, with stand-ins for rlp and gh that print what they get.

set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
mkdir "$dir/bin"
cat >"$dir/bin/rlp" <<'EOF'
#!/usr/bin/env bash
# Quotes an argument with a space or an empty one, so two arguments joined
# into one don't look like two.
out=rlp
for arg in "$@"; do
	if [[ -z $arg || $arg == *[[:space:]]* ]]; then
		out+=" '$arg'"
	else
		out+=" $arg"
	fi
done
echo "$out"
if [[ $2 == *'#14' ]]; then
	echo "WARNING rlp:codex:off switches off codex"
fi
[[ $2 != *'#13' ]]
EOF
# The open pull requests: #4 with head aaa, #5 and #6 with head bbb.
cat >"$dir/bin/gh" <<'EOF'
#!/usr/bin/env bash
filter=${*: -1}
jq -r "$filter" <<<'[{"number":4,"head":{"sha":"aaa"}},{"number":5,"head":{"sha":"bbb"}},{"number":6,"head":{"sha":"bbb"}}]'
EOF
chmod +x "$dir/bin/rlp" "$dir/bin/gh"
export PATH="$dir/bin:$PATH" GITHUB_REPOSITORY=octo/repo
unset GITHUB_EVENT_NAME

failures=0
# check <name> <event JSON> <expected output> [VAR=value...]
# The run must succeed, unless WANT=fail is set for the call.
check() {
	local name=$1 event=$2 expected=$3
	shift 3
	printf '%s' "$event" >"$dir/event.json"
	local output actual status=0
	output=$(env GITHUB_EVENT_PATH="$dir/event.json" "$@" bash "$here/gate.sh" 2>&1) || status=$?
	actual=$(grep -v '^::' <<<"$output" || true)
	if [[ $actual != "$expected" ]]; then
		printf 'FAIL %s\nexpected:\n%s\nactual:\n%s\n' "$name" "$expected" "$actual"
		failures=$((failures + 1))
	elif [[ ${WANT:-ok} == fail && $status -eq 0 ]]; then
		printf 'FAIL %s: the run succeeded\n' "$name"
		failures=$((failures + 1))
	elif [[ ${WANT:-ok} != fail && $status -ne 0 ]]; then
		printf 'FAIL %s: the run failed with %s\n' "$name" "$status"
		failures=$((failures + 1))
	else
		echo "ok   $name"
	fi
}

repo='{"url":"https://api.github.com/repos/octo/repo"}'
other='{"url":"https://api.github.com/repos/someone/repo"}'

check "pull request" '{"pull_request":{"number":7}}' "rlp gate octo/repo#7"
check "comment on a pull request" '{"issue":{"number":8,"pull_request":{}}}' "rlp gate octo/repo#8"
check "comment on an issue" '{"issue":{"number":9}}' \
	"No pull request to check for this event."
check "check run" "{\"check_run\":{\"head_sha\":\"aaa\",\"pull_requests\":[{\"number\":3,\"base\":{\"repo\":$repo}},{\"number\":2,\"base\":{\"repo\":$other}}]}}" \
	"rlp gate octo/repo#3"
check "check run of a fork" '{"check_run":{"head_sha":"bbb","pull_requests":[]}}' \
	"rlp gate octo/repo#5
rlp gate octo/repo#6"
check "workflow run of a fork" '{"workflow_run":{"head_sha":"aaa","pull_requests":[]}}' \
	"rlp gate octo/repo#4"
check "schedule" '{}' "rlp gate octo/repo#4
rlp gate octo/repo#5
rlp gate octo/repo#6" ALL_OPEN=true
check "input" '{"pull_request":{"number":7}}' "rlp gate octo/repo#12" PULL_REQUEST='#12'
check "arguments" '{"pull_request":{"number":7}}' \
	"rlp gate octo/repo#7 --bot codex,sourcery --waive cubic --clean-streak codex=2 --clean-streak sourcery=1 --max-reviews codex=3 --context ready --target-url https://example.com --dry-run --request" \
	BOT=codex,sourcery WAIVE=cubic CLEAN_STREAK='codex=2, sourcery=1' MAX_REVIEWS=codex=3 \
	CONTEXT=ready \
	TARGET_URL=https://example.com DRY_RUN=true REQUEST=true
WANT=fail check "failure" '{}' "rlp gate octo/repo#13" PULL_REQUEST=13
WANT=fail check "not a number" '{}' "" PULL_REQUEST='7; rm -rf /'
WANT=fail check "an option" '{}' "" PULL_REQUEST=-n
WANT=fail check "only a #" '{}' "" PULL_REQUEST='#'
WANT=fail check "two numbers" '{}' "" PULL_REQUEST="7
8"

# A failed gate fails the run.
printf '{}' >"$dir/event.json"
if GITHUB_EVENT_PATH="$dir/event.json" PULL_REQUEST=13 bash "$here/gate.sh" >/dev/null 2>&1; then
	echo "FAIL a failed gate fails the run"
	failures=$((failures + 1))
else
	echo "ok   a failed gate fails the run"
fi

# A pull request that isn't a number fails the run with an error.
if out=$(GITHUB_EVENT_PATH="$dir/event.json" PULL_REQUEST='7; rm -rf /' bash "$here/gate.sh" 2>&1); then
	echo "FAIL a pull request that isn't a number fails the run"
	failures=$((failures + 1))
elif [[ $out != *"::error::"* ]]; then
	printf 'FAIL a pull request that isn'"'"'t a number has no error:\n%s\n' "$out"
	failures=$((failures + 1))
else
	echo "ok   a pull request that isn't a number fails the run"
fi

# A warning of rlp becomes an annotation.
out=$(GITHUB_EVENT_PATH="$dir/event.json" PULL_REQUEST=14 bash "$here/gate.sh" 2>&1)
if [[ $out != *"::warning::rlp:codex:off switches off codex"* ]]; then
	printf 'FAIL a warning becomes an annotation:\n%s\n' "$out"
	failures=$((failures + 1))
else
	echo "ok   a warning becomes an annotation"
fi

exit "$failures"
