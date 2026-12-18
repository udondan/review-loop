#!/usr/bin/env bash
# Runs `rlp gate` for the pull requests of the event: the one in
# PULL_REQUEST, every open one with ALL_OPEN=true, or the ones the event
# names. An event without pull requests but with a head commit, such as a
# check run or workflow run of a fork, gets the open pull requests with that
# head. Fails if the gate failed for any of them.

set -euo pipefail

repo=$GITHUB_REPOSITORY
event=${GITHUB_EVENT_PATH:-/dev/null}

# The input names exactly one pull request, with or without a leading #.
if [[ -n ${PULL_REQUEST:-} && ! $PULL_REQUEST =~ ^#?[0-9]+$ ]]; then
	echo "::error::The input pull-request must be the number of one pull request."
	exit 1
fi

open_pulls() {
	gh api --paginate "repos/$repo/pulls?state=open" --jq ".[] | $1"
}

numbers() {
	if [[ -n ${PULL_REQUEST:-} ]]; then
		printf '%s\n' "${PULL_REQUEST#\#}"
		return
	fi
	if [[ ${ALL_OPEN:-false} == true ]]; then
		open_pulls .number
		return
	fi
	local named
	named=$(jq -r --arg repo "$repo" '
    (.pull_request.number // empty),
    (if .issue.pull_request then .issue.number else empty end),
    ((.check_run // .check_suite // .workflow_run // {}).pull_requests // []
      | .[] | select(.base.repo.url | endswith("/repos/" + $repo)) | .number)
  ' "$event")
	if [[ -n $named ]]; then
		printf '%s\n' "$named"
		return
	fi
	local sha
	sha=$(jq -r '(.check_run // .check_suite // .workflow_run // {}).head_sha // empty' "$event")
	if [[ -n $sha ]]; then
		open_pulls "select(.head.sha == \"$sha\") | .number"
	fi
}

args=()
[[ -n ${BOT:-} ]] && args+=(--bot "$BOT")
[[ -n ${WAIVE:-} ]] && args+=(--waive "$WAIVE")
streaks=${CLEAN_STREAK:-}
for streak in ${streaks//,/ }; do
	args+=(--clean-streak "$streak")
done
limits=${MAX_REVIEWS:-}
for limit in ${limits//,/ }; do
	args+=(--max-reviews "$limit")
done
[[ -n ${CONTEXT:-} ]] && args+=(--context "$CONTEXT")
[[ -n ${TARGET_URL:-} ]] && args+=(--target-url "$TARGET_URL")
[[ ${DRY_RUN:-false} == true ]] && args+=(--dry-run)
[[ ${REQUEST:-false} == true ]] && args+=(--request)

# Without mapfile and with the guarded expansion below, it also runs with
# the bash 3.2 of macOS.
pulls=$(numbers | sort -nu)
if [[ -z $pulls ]]; then
	echo "No pull request to check for this ${GITHUB_EVENT_NAME:-event}."
	exit 0
fi
failed=0
for number in $pulls; do
	if [[ ! $number =~ ^[0-9]+$ ]]; then
		echo "::error::'$number' is not the number of a pull request."
		failed=1
		continue
	fi
	echo "::group::$repo#$number"
	# A warning of rlp, such as a label that switches off a bot the
	# repository requires, becomes an annotation of the run.
	if ! rlp gate "$repo#$number" ${args[@]+"${args[@]}"} | sed 's/^WARNING /::warning::/'; then
		echo "::error::The gate of #$number failed."
		failed=1
	fi
	echo "::endgroup::"
done
exit "$failed"
