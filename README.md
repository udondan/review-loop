# review-loop

[![Test](https://github.com/udondan/review-loop/actions/workflows/test.yml/badge.svg?branch=main)](https://github.com/udondan/review-loop/actions/workflows/test.yml?query=branch%3Amain)
[![Coverage](https://codecov.io/gh/udondan/review-loop/graph/badge.svg)](https://codecov.io/gh/udondan/review-loop)
[![License](https://img.shields.io/github/license/udondan/review-loop)](https://github.com/udondan/review-loop/blob/main/LICENSE)
[![Docker](https://img.shields.io/docker/v/udondan/review-loop?sort=semver&label=docker)](https://hub.docker.com/r/udondan/review-loop)
[![udondan/review-loop MCP server](https://glama.ai/mcp/servers/udondan/review-loop/badges/score.svg)](https://glama.ai/mcp/servers/udondan/review-loop)

`rlp` helps you work through the findings that AI review bots leave on pull
requests: Codex, Sourcery, CodeRabbit, Copilot, Gemini, Claude, Cursor
Bugbot, Greptile, Graphite, Qodo, cubic and others.

Bots raise the same finding again after it was answered. review-loop records
every finding you reject or fix, recognizes it when it comes back and answers
it with the earlier reason, so a review loop ends instead of going in circles.

> [!NOTE]
> review-loop is in early development. Its commands and file formats may still
> change.

## Installation

```sh
brew install udondan/software/review-loop   # macOS and Linux
cargo install review-loop                   # from source
docker pull udondan/review-loop             # see Docker below
```

The [releases](https://github.com/udondan/review-loop/releases) also have
binaries for Linux (x86_64, aarch64, static), macOS and Windows.
`SHA256SUMS.txt` lists the checksums of the archives and is signed with the
GPG key `7B25F508D9CE8CD038695AC2F111A9BDD62F384A`:

```sh
gpg --keyserver hkps://keys.openpgp.org --recv-keys 7B25F508D9CE8CD038695AC2F111A9BDD62F384A
gpg --verify SHA256SUMS.txt.asc SHA256SUMS.txt
sha256sum --check --ignore-missing SHA256SUMS.txt
```

The Docker image is signed with cosign by the release workflow:

```sh
cosign verify udondan/review-loop \
  --certificate-identity-regexp '^https://github.com/udondan/review-loop/\.github/workflows/publish\.yml@refs/(tags/v.*|heads/main)$' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
```

## Usage

```sh
# Reject a finding: reply with the reason, resolve its thread, record it.
rlp reject owner/repo#123 <id> --reason "Intended: the value is checked above."
rlp reject owner/repo#123 <id> --reason-file reason.md
# --amend replaces the reason of a recorded rejection, also for later repeats,
# and replies with the new one.
rlp reject owner/repo#123 <id> --reason "..." --amend

# Mark a finding as fixed, by default in the commit checked out here, if this
# is a checkout of the branch of the pull request, else in its head. The
# commit has to be in the pull request, also if it came in with the base
# branch, and not before the one the finding was raised on; a commit just
# pushed is waited for up to fixed.wait_secs.
# --amend corrects the commit of a recorded fix and says so in a reply, or
# turns a recorded rejection into a fix, so its reason answers no more repeats.
rlp fixed owner/repo#123 <id> [--sha <commit>] [--note "Moved the check."] [--amend]

# Record findings you already answered by hand, without writing to GitHub.
# The reason of a thread is your last reply in it.
rlp record owner/repo#123 <id>... [--reason "..."]

# Find the open findings of bots that repeat a rejected one or that a rule
# covers, answer them with the earlier reason or the rule's reply, resolve and
# record them. Prints REPEAT, RULE or NEW for each.
rlp check owner/repo#123 [<id>...]
rlp check owner/repo#123 --dry-run   # only report: WOULD_REPEAT, WOULD_RULE or NEW

# Rules: kinds of findings that are answered the same way on every pull
# request. --repo changes the rules of the repository instead of yours.
rlp rule add unwrap-in-tests --description "unwrap() in tests" \
  --reply "Panicking is fine in tests." --path "tests/**" [--bot codex] [--repo]
rlp rule promote owner/repo#123 <id> <rule-id>   # turn a rejection into a rule
rlp rule list
rlp rule rm unwrap-in-tests [--repo]

rlp list owner/repo#123     # the recorded findings of a pull request
rlp list <url> --json       # the same as JSON lines

# The pull requests rlp worked on in the last 30 days, in which directory and
# in which session of Claude Code or Codex, the latest first: a line for each
# directory and session, so a pull request may have several. Commands with
# --max-age, which only show one, don't count. With --json, as JSON lines.
rlp recent

# In cmux: the overview of the window in its Dock, see "cmux" below. With a
# pull request, that one is chosen.
rlp open
rlp open <url>

# What each bot came to for the head of the pull request, and the open
# review threads. With --json, one JSON object.
rlp status owner/repo#123

# Ask the bots for a review of the head, for example after a push. A bot
# with fewer results for the head than its clean_streak is asked again if
# it wasn't asked since its latest result. Prints REQUESTED, SKIPPED or,
# with --dry-run, WOULD_REQUEST for each bot.
rlp request owner/repo#123
rlp request owner/repo#123 --bot codex,sourcery --dry-run
# Ask a bot again that never answered, although it was asked for the head.
rlp request owner/repo#123 --bot greptile --again

# Whether the pull request is ready to merge. Prints READY or NOT_READY and
# exits with 0 or 1. With --json, one JSON object.
rlp ready owner/repo#123
rlp ready owner/repo#123 --bot codex --clean-streak codex=2
rlp ready owner/repo#123 --waive sourcery   # don't wait for sourcery, this once
# Don't wait for sourcery on this pull request from now on: adds the label
# rlp:sourcery:off, which every later command and the gate see. --drop
# removes it again.
rlp waive owner/repo#123 sourcery
# The same, but each part of the pull request that any rlp command read at
# most 120 seconds ago comes from the store instead of GitHub.
rlp ready owner/repo#123 --max-age 120

# Merge the pull request, but only if it is ready, and only the head that was
# checked: GitHub refuses the merge if someone pushed in between. Prints the
# lines of ready, then MERGED, WOULD_MERGE (--dry-run) or NOT_MERGED, and
# exits with 0 or 1. Takes the options of ready. --dry-run checks only the
# readiness and the method: GitHub may still refuse, for example for its
# branch protection.
rlp merge owner/repo#123
rlp merge owner/repo#123 --method squash --subject "feat: all of it (#123)" --body-file body.txt

# Watch the pull request until it is ready, closed or the time is up: answer
# repeated findings, ask the bots for reviews and print a line per change.
rlp watch owner/repo#123 --request --timeout 3600

# How the findings were handled, for example before or after the merge.
# With --json, one JSON object.
rlp report owner/repo#123

# The bots and whether each is active: the ones request asks and ready waits
# for when no --bot names them. on and off switch them, reset goes back.
rlp bots
rlp bots off sourcery --local
rlp bots on codex,coderabbit --global

# Set the commit status "review-loop/ready (<base>)" of the head to whether
# the pull request is ready, for a required status check. --dry-run only
# prints it. --request then asks the bots it waits for, like request.
rlp gate owner/repo#123 --target-url https://example.com/run/1
```

A pull request is given as `owner/repo#123`, `github:owner/repo#123` or its
URL. A finding is the ID of the first comment of its review thread, or of a
bot's comment on the conversation; the latter is answered with a new comment
that links to it. Some bots put several findings into one review or comment,
for example findings outside the diff. Each of them is `<id>.<n>`, the `n`th
finding in the review or comment `<id>`, and is answered with a new comment
that links to it and quotes the finding's first line. `check` lists them too.

`check` compares findings with the rejected findings of the same pull
request. Without a language model, a finding repeats one with the same text,
ignoring case, spacing and HTML comments. With a model configured in `[llm]`,
the other findings are compared by meaning in one call; only answers the model
is certain about count. If the model fails, `check` warns and treats them as
new.

After the rejections of the pull request, `check` compares findings with the
rules. A rule has an ID, a description of the findings it covers and the
reply they get; it can be limited to one bot (`--bot`) and to files that
match a glob (`--path`: `*` and `?` match within a folder, `**` across
folders, and a glob without `/` matches the file name in any folder). The
model decides whether a finding is of the kind a rule describes and raises no
other problem; without a model, only a finding with the same text as the
rule's `--example` matches. `rlp` never makes up rules: they come from
`rule add`, or from `rule promote`, which turns a rejected finding into a
rule that covers findings of the same bot, describes them and answers them
with the reason, and keeps the finding as its example. Your rules are in `rules.toml` next to the user
configuration, those of a repository in `.github/review-loop-rules.toml`;
where both have a rule with the same ID, yours counts. `rule` rewrites these
files, so comments in them are lost.

`status` prints `HEAD <sha>`, then `BOT <bot> <state> <url>` for every bot
that took part, then `OPEN <id> <bot or author> <path:line> <url>` for every
open review thread and every result comment that is a finding itself (see
`needs_finding` in the configuration). The state is the bot's latest result for the head:
`clean`, `findings`, `quota` (its usage limit was reached), `error` or
`declined` (it would not review the pull request, for example because it is
too large); it is
`waiting` while there is none, `reviewing` while there is none but the bot
shows that its review of the head is under way (for example a running check
run), and `unknown` for a bot whose adapter does not describe its results.
`request` does not ask a bot that is `reviewing`, unless it showed no sign of its review for `request.retry_secs`. A result counts for the head if it names the head
commit, or, when it names no commit, if it came after the head was committed.
A quota of an earlier head holds for the head too, until the bot reports
something else or shows that it reviews the head.
Some bots report their results only in a check run; GitHub lists the latest
run of a check for a commit, so such a bot has at most one result per head.
If the token may not read checks, `status` and `request` warn on stderr and go
on without these results; `ready` and `watch` need the checks and fail.
All built-in bots have their results described.

`request` asks the bots given with `--bot`, or else the
[active bots](https://github.com/udondan/review-loop#choosing-the-bots), or
else every bot that took part or has `ready.required = true`, the way `[bots.<name>.request]` says. It skips a bot that reviews every push by
itself (mode `auto`, the default), that is turned off (`off`), whose result
for the head is `clean` or `findings`, or that was already asked: by the same
comment since the head was committed, as a pending reviewer, or with the
label on the pull request. A bot asked by comment that still has no result
for the head after `request.retry_secs` (3600) is asked again; `0` turns that
off. `watch --request` and `gate --request` ask again the same way. With
`--again`, `request` asks a bot by comment or as a reviewer even if it was
asked already or shows a review under way, for example when it never
answered; a bot asked by label is still skipped while it has the label.

`ready` prints `HEAD <sha>`, then `BOT <bot> ready|waiting|waived <state>
<passes>/<needed> <url>` for every required bot, the `OPEN` lines of
`status`, `CHECK <state> <name> <url>` for every check run or commit status
of the head that is `pending` or a `failure`, or `pending` with `-` as its URL
if the base branch requires it and nothing has reported it yet, or with the
URL of its workflow run if the newest run waits for approval, `CONFLICT` if the pull request
conflicts with its base branch, `BEHIND` if it is behind a base branch whose
rules want branches up to date before merging (`BEHIND updating` where the
repository brings it up to date by itself, see `ready.updates_branches`),
`CLOSED` if it was closed or
merged, and finally `READY` or `NOT_READY`. A pull request is ready when it is open,
every required bot has at least `needed` results of `clean` or `findings`
for the head and no open thread, no review thread is open, every check
passed, it has no conflict and it is not `BEHIND`. Where the token may not
read the rules of the base branch, `ready` checks neither whether it is
behind nor whether a required check is missing. To see that a required check
waits for approval, as on a pull request from a fork, the token also has to
read the workflow runs (`actions: read`); `ready` then prints `WARNING check
"<name>" waits for approval of its workflow run: <url>` as well, until someone
approves the run. Runs that no required check comes from don't count. While GitHub has not
computed yet whether it conflicts, `ready` counts it as without conflict. The required bots are the
ones given with `--bot`, or else the
[active bots](https://github.com/udondan/review-loop#choosing-the-bots), or
else every bot that took part, whose results
`rlp` can read and whose request mode is not `off`; `[bots.<name>.ready]`
changes that. Without a required bot, a pull request is never ready, unless
its author or branch waives every bot.
`--clean-streak <bot>=<n>` overrides how many results a bot needs. Exit
code 2 means an error.

If the review check of a bot (`checks` of its adapter) passed for the head
but the bot posted no result for it within a minute, no review is coming.
`ready` then prints `WARNING <bot>: check "<name>" is done, but there is no
result for <sha>` after the `HEAD` line, and `watch` prints it once. The bot
still counts as not done, since it reviewed nothing: look at the log of the
check, then run it again, or waive the bot.

Every `rlp` command keeps each part of a pull request it reads from GitHub
in the store, with the time it read it: the pull request's state, its review
threads, comments, reviews and the checks of a commit. `ready`, `status` and
`bots <pr>` take `--max-age <seconds>`: a part read at most that long ago
comes from the store, only older parts are read anew. The state of the pull
request (open or closed, its head, its labels) is never older than five
minutes, and the configuration in the repository never older than an hour,
however large the number. What a commit
changes against a commit of the base never ages, so earlier commits are
compared with it only once. Readiness and what
depends on the active bots are worked out from the parts every time, so
after `rlp bots on|off` the answer changes without asking GitHub. A status
line or an editor can show the pull request every few seconds while a
`watch` polls it, without asking GitHub twice. A command that changes the
pull request (a reply, a resolved thread, a comment, a label, a merge)
drops the parts it changed. `merge` always asks GitHub.

When GitHub can't answer a read for the moment (status 500, 502, 503 or 504),
or the connection to it fails before the answer comes, `rlp` asks up to five
more times, with growing pauses of about half a minute in all, before it
fails. It sends a write, such as a reply or a merge, only once, since GitHub
may have done it all the same.

The store also keeps the answers of GitHub's REST API with their `ETag`.
When a part is read anew, `rlp` asks only whether the answer changed; GitHub
doesn't count an unchanged one against the rate limit. Each time a command
keeps or drops a part of a pull request, it writes the stamp file of that
pull request anew; `rlp --json ready` names the file as `stamp`. Whatever
shows the pull request can watch the file's time and read again as soon as
it changes. On Linux and macOS, only your user can read the parts and
answers in the store, since they may come from a private repository.

The store does not grow for ever. Once a command finds a pull request
merged, closed or reopened, all but its state goes, since it may lack what
came last; what is read from then on is kept again. When a command reads a
new head, the parts that compared the earlier head with the base go. Parts
that no command wrote for 30 days are removed, at most once a day, also
those of merged pull requests; the answers of the REST API go once they were
of no use for three days. The records of
answered findings (`<pull request>.jsonl`) stay, so `watch` still knows a
repeat.

A bot that finds something in every push keeps a pull request in the loop.
`ready.max_reviews` caps how many reviews of the pull request a bot gets,
one per commit it came to `clean` or `findings` for; `--max-reviews
<bot>=<n>` overrides it. Once a bot has that many, `request` and `watch
--request` no longer ask it, and `ready` no longer waits for its review of
the head: the pull request is ready for it when none of its review threads
is open and it isn't reviewing the head right then. Its line then ends with
`max_reviews <reviews>/<max>`. The limit is at least 1; to leave a bot out,
switch it off with `rlp bots off`.

A required bot that `declined` the head keeps the pull request from being
ready: waiting does not change that, so someone has to decide. `--waive
<bot>` (comma-separated, like `--bot`) and the label `rlp:<bot>:off` on
the pull request (`ready.off_label`) waive a bot: the pull request no
longer waits for it, and `report` lists the waivers of labels. `--waive`
counts for the one command it is given to; the label counts for every
later `ready`, `merge`, `watch`, the gate and whatever shows the pull
request. `rlp waive <pr> <bot>[,<bot>]` adds the label and removes
`rlp:<bot>:on` (`WAIVED <bot> <label>`), and with `--drop` removes it
(`UNWAIVED <bot> <label>`). A bot with
`ready.on_declined = "skip"` is not required once it declined the head.

A bot that reviews through a workflow with secrets, such as the Claude Code
GitHub Action, can't review pull requests from forks, as they get no
secrets. `ready.waive_forks = true` waives such a bot for pull requests
from forks; the other bots still count for them. `ready` shows the bot as
`waived`, and `report` names the reason (`WAIVED <bot> fork`).

Pull requests of dependency bots or release tools often need no review.
`ready.waive_authors` waives every bot for the pull requests of the listed
accounts, by login, such as `renovate[bot]`. `ready.waive_branches` does so
for head branches of the repository itself, where `*` matches any text,
such as `release-please--*`; a pull request from a fork never matches.
`ready` shows the bots as `waived`, and `report` names the reason
(`WAIVED all author <login>` or `WAIVED all branch <name>`). Each entry
skips the review of the whole pull request, also of commits that other
people push to it later. The entries of your configuration count, and those
in `.github/review-loop.toml` of the base branch, unless you name the bots
with `--bot`. `watch` asks no bot for a waived pull request.

A rebase onto the base branch gives the pull request a new head, but often
the same changes. A result of a bot for an earlier commit of the pull
request counts for the head if both change the same, each compared with its
merge base with the base branch, apart from shifted line numbers: `ready`
does not wait for the bot again, and `request` does not ask it. This covers
results that name their commit and the checks of heads that a force push
replaced. If the changes differ, for example after a conflict was resolved,
or if GitHub can't compare them in full, the bot has to review the head
again. With `--json`, `commit` names the earlier commit whose result counts.
A bot does not see how the unchanged changes work with the new commits of
the base branch, so keep the tests as required checks.
`ready.same_changes = false` turns this off for a bot.

`watch` polls the pull request every `--interval` seconds (default
`watch.interval_secs`, 60), and every `watch.settle_interval_secs` (15, at
most `--interval`) while at most one check or review is still outstanding
and no finding, failed check or conflict waits for you. On github.com it
also looks again about two seconds after GitHub tells of a change: a check
suite done, a review, a push, a merge or close, or a conflict. It learns of
them through GitHub's event subscriptions, a preview that GitHub enables
account by account. Where GitHub turns rlp's own subscription down
because it enables the preview for the GitHub CLI only, rlp listens through
`gh event listen` (`forge.github.events_command`; `[]` to only poll there).
`watch.events` sets this: `auto` (the default) uses them
where they are available and only polls otherwise, `on` does the same but
prints a `WARNING` when they are not available, and `off` only polls. The
regular polls go on either way, and `--dry-run` never subscribes. It prints a line for each change: `HEAD <sha>`
at the start and after a push, `FINDING <id> <path:line> <url>` for a new
finding of a bot, `REPEAT` and `RULE` (or, with `--dry-run`, `WOULD_REPEAT`
and `WOULD_RULE`) like `check` for a finding it answered, `REQUESTED` or
`WOULD_REQUEST` like `request`, the `BOT` and `CHECK` lines of `ready` when
they change (a check that passes again shows as `success`), `THREAD`, like
`OPEN`, for a review thread a person opened, `CONFLICT` when the pull
request comes to conflict with its base branch, `BEHIND` when it falls behind
a base branch that wants it up to date (`BEHIND updating` where the
repository brings it up to date by itself), `WARNING` when the language
model failed or the check of a bot is done without a result, `ERROR` when a poll failed, and `LIMITED` with the time of the
reset when GitHub's rate limit is used up: the watch then waits for the reset
and goes on by itself, unless `--timeout` ends it first. It ends with `READY` (exit code
0), `DECLINED <bot> <url>` when a required bot that is not waived declined
the head, `CLOSED` when the pull request was closed or merged, or `TIMEOUT`
after `--timeout` seconds (all three exit code 1). After five failed polls in a row it
gives up with exit code 2; polls at the rate limit don't count. With `--request` (or `watch.request = true`), it
asks each bot once for each head, like `request`, and again after each
result while it has fewer than its `clean_streak` (a bot asked by label
keeps its label and isn't asked again). It
takes `--bot`, `--clean-streak`, `--max-reviews` and `--waive` like `ready`. With `--json`, each line is
a JSON object whose `event` says what it is.

`report` prints `PR <url> open|merged|closed`, with the merge commit of a
merged pull request, then a line per recorded finding like `list`
(`FIXED`, `REJECTED`, `REPEAT` or `RULE`), `OPEN <id> <bot> <path:line>
<url>` for every open finding of a bot that is not recorded, `WAIVED <bot>`
for every bot a label waives, `WAIVED <bot> fork` for every bot that
`ready.waive_forks` waives, and finally `TOTAL` with how many there are of
each.

`gate` sets a commit status of the head, so that branch protection can
require it: `success` when the pull request is ready, `failure` when a
required bot that is not waived declined the head, and `pending` otherwise,
with what it waits for, `Merge conflict` or `Behind its base branch`, as the description. It prints the lines of `ready`,
then `GATE <state> <outcome> <context> <description>`, and exits with 0
whether the pull request is ready or not. Each run is short and never waits,
so run it again on every event that can change the result. It differs from
`ready` where a status check needs it to:

- The repository configuration comes from `.github/review-loop.toml` of the
  base branch, not from the pull request or the checkout. Only people who
  can push to the base branch change it, so it may set `ready` and every key
  of a bot, but nothing else besides `replies`.
- The checks don't count: the gate is a check itself. Make your other checks
  required in branch protection as well.
- A label that switches a bot on or off counts only if the account that
  added it last has write access, since anyone who can triage may add
  labels. `rlp gate` prints a `WARNING` for each label that doesn't count
  and each label that switches off a bot of `ready.bots`; the action shows
  them as annotations. `ready.waive_authors` and `ready.waive_branches`
  count as they are.
- The context is `review-loop/ready (<base>)` (`--context`, where `{base}`
  is the base branch). A commit status belongs to the commit, not to the
  pull request, so while another open pull request to the same base has the
  same head, the status stays `pending`. Without `{base}` the context is the
  same for every base, so any open pull request with the same head counts.
- It writes nothing if the head already has the same status (`unchanged`),
  or if a later run wrote one while this run was reading (`stale`), so an
  overlapping older run never overwrites a newer result. The outcome is
  `written` otherwise, `dry_run` with `--dry-run`, and `closed` for a closed
  pull request, which gets no status.

With `--request`, the gate then asks each required bot that is neither done
with the head nor waived for a review, like `rlp request`, and prints its
`REQUESTED`, `SKIPPED` or `WOULD_REQUEST` lines before the `GATE` line. How
a bot is asked comes from the configuration of the base branch. A bot that
was asked for the head already is skipped, and of two runs that ask by
comment at the same time, the later one deletes its comment, so a bot is
asked once. As GitHub may list a new comment a moment late, it reads the
comments again, a few times with growing pauses, while its own is missing.

The token needs the permission to write commit statuses, besides reading the
pull request, its comments, reviews, labels and checks, and the contents of
the repository for the configuration of the base branch. With `--request` it
also writes comments, labels and review requests. If `RLP_REQUEST_TOKEN` is
set, `rlp gate` asks the bots with that token instead, for example with one of
a user, because some bots ignore requests from other bots.
[The GitHub Action](https://github.com/udondan/review-loop#merge-gate-as-a-github-action) runs it for you.

`rlp` reads the GitHub token from `GH_TOKEN` or `GITHUB_TOKEN`, otherwise
from `gh auth token`.

## Claude

`rlp` reads two kinds of Claude reviews, both posted by `claude[bot]`:

- Claude Code Review, the managed review of the Claude GitHub App (Team and
  Enterprise plans). Its check run "Claude Code Review" tells the result.
- A review by the
  [Claude Code GitHub Action](https://github.com/anthropics/claude-code-action),
  which also works with a Pro or Max subscription. What the action writes
  depends on its prompt, so the prompt has to end the review with a
  top-level comment whose last line is the result:

  ```text
  Review result: no issues found in <sha of the reviewed commit>
  Review result: 2 issues found in <sha of the reviewed commit>
  ```

  Findings go into inline comments. If the result names issues but Claude has
  no inline comment on that commit, for example because posting it failed,
  the summary comment itself is a finding: `rlp` lists it as open, and the
  pull request is not ready until you answer it with `rlp reject` or
  `rlp fixed`, or with a comment of your own that links to it. The workflow
  [claude-review.yml](https://github.com/udondan/review-loop/blob/main/.github/workflows/claude-review.yml)
  of this repository does that on every push. It needs the Claude GitHub App
  on the repository and a token from `claude setup-token` in the secret
  `CLAUDE_CODE_OAUTH_TOKEN`. The action only reviews while the workflow file
  of the pull request is the same as on the default branch: on a pull
  request that adds or changes it, the run succeeds without a review and
  says so in an annotation. The adapter counts the job "Claude review" of
  the workflow as Claude's check, so `rlp` reads that annotation and shows
  Claude as `declined` there, and also where the job was skipped, such as
  on a draft or a pull request from a fork. A workflow whose job has
  another name sets it in `checks` of `[bots.claude]`.

Both review every push by themselves, so `rlp request` does not ask Claude.

## Choosing the bots

By default `request` asks, and `ready`, `merge` and `watch` wait for, every
bot that took part in the pull request or has `ready.required = true`. To
choose the bots instead, set `ready.bots`, the active bots. The first of
these that sets them counts:

1. `review-loop.toml` in the git directory of the checkout you run `rlp` in
   (`.git/review-loop.toml`), which all its worktrees share. It counts only
   for pull requests of a repository that is a remote of the checkout, and
   may set nothing but `ready.bots`.
2. your `config.toml`.

For a pull request, `ready.bots` in `.github/review-loop.toml` of its base
branch comes first, for every command: `rlp gate` reads only that file, and
the other commands read it from GitHub too, so they wait for the same bots
as the gate. `--bot` overrides them all.

On top of that, two labels switch a bot for one pull request:
`rlp:<bot>:on` makes the pull request wait for it, and `rlp:<bot>:off` lets
it go without it and keeps it from being asked (`ready.on_label`,
`ready.off_label`; `{bot}` is its name, empty turns a label off). With
both, off wins. A label counts only if the account that added it last has
write access. `rlp bots on|off <bot> --pr <pr>` sets them, and the plugin's
pane does when it shows a pull request; `rlp bots reset --pr <pr>` removes
them.

Where the repository names its bots and your list (the local file or your
`config.toml`) differs from it, `watch`, `request` and `bots <pr>` add the
labels that make up for it, so the gate waits for your bots too: a bot only
in your list gets `rlp:<bot>:on`, a bot only in the repository's
`rlp:<bot>:off`, with a `WARNING`. A bot that has one of the labels already
keeps it, and `--bot` adds none. Without write access, the warning says so,
and the gate decides without the labels.

A bot that is not active is still recognized: its findings stay findings of
a bot, and an open thread of it keeps the pull request from being ready,
but nobody asks it or waits for its review.

```sh
# The bots and whether each is ON, OFF or, while none is chosen, AUTO: it
# counts if it takes part. With a pull request, the local file counts only if
# the checkout has its repository as a remote.
rlp bots [owner/repo#123]

# Switch bots on or off, in the local file (--local) or your configuration
# (--global). Without either, the local file if there is one, else your
# configuration. The first change starts from the bots active now. A local
# file that comes back to the bots active without it is removed.
rlp bots on coderabbit
rlp bots off sourcery --local

# Remove the active bots from the file, so the next one counts again.
rlp bots reset --local
```

The files are read again on every poll, so a running `rlp watch` follows a
change. With `--json`, `rlp bots` prints one JSON object.

With a pull request, `rlp bots` also shows how each bot that is active or
took part reviewed it:

```text
ON codex clean passed 3/4 pending 0 findings 13 open 2
ON greptile waiting passed 2/2 pending 1 findings 4 open 0
```

That is its state for the head, the reviews that came to `clean` or
`findings` out of all reviews with a result (one per reviewed commit, the
others ran into a quota, an error or declined), whether it still owes the
head a review (`waiting` or `reviewing`), and its findings: all of them and those neither fixed nor
rejected. The JSON has each review result on its own.

## Merge gate as a GitHub Action

The action runs `rlp gate` in GitHub Actions, so branch protection can
require the reviews of the bots for every merge, also for those that don't
go through `rlp`. Each run takes a few seconds and never waits: it sets the
commit status `review-loop/ready (<base>)` of the head and ends. The status
is the required check, not the job. A new push starts without the status,
which blocks the merge until a run sets it.

The action downloads the `rlp` release of the tag it is used by, checks the
signature of `SHA256SUMS.txt` against the release key that comes with the
action, and the checksum of the archive. It never checks out or runs code
of the pull request.

Add two workflows to the repository. The first runs the gate on every event
that can change the result, and every 15 minutes for what has no event, such
as a resolved review thread or a reaction:

```yaml
# .github/workflows/review-loop-gate.yml
name: review-loop gate

on:
  # Runs in the context of the base branch, also for forks. Nothing is
  # checked out.
  pull_request_target:
    types: [opened, synchronize, reopened, edited, labeled, unlabeled]
  issue_comment:
    types: [created, edited, deleted]
  check_run:
    types: [completed]
  workflow_run:
    workflows: [review-loop relay]
    types: [completed]
  schedule:
    - cron: "*/15 * * * *"
  workflow_dispatch:
    inputs:
      pull-request:
        description: The number of the pull request; empty for every open one.

permissions:
  contents: read
  pull-requests: read
  issues: read
  checks: read
  statuses: write

jobs:
  gate:
    if: github.event_name != 'issue_comment' || github.event.issue.pull_request
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - uses: udondan/review-loop@v0
        with:
          pull-request: ${{ inputs.pull-request }}
          all-open: ${{ github.event_name == 'schedule' || (github.event_name == 'workflow_dispatch' && !inputs.pull-request) }}
```

The second passes reviews on: for a pull request from a fork, a review
event only gets a read-only token. It needs no permissions and runs nothing;
its completion starts the gate above with the token of the base repository:

```yaml
# .github/workflows/review-loop-relay.yml
name: review-loop relay

on:
  pull_request_review:
  pull_request_review_comment:

permissions: {}

jobs:
  relay:
    runs-on: ubuntu-latest
    timeout-minutes: 1
    steps:
      - run: "true"
```

GitHub blocks `pull_request_target` by default in public repositories, at
least in newly created ones: every run of the gate for this event then ends as
a "Startup failure", and the gate only reacts to the other events. The gate
uses the event safely, since it never checks out or runs code of the pull
request. An Actions policy allows it for this workflow alone. The policy is an
allowlist, so it names every event of the workflow. Run this in a clone of the
repository, where `gh` fills in `{owner}` and `{repo}`:

```sh
gh api -X POST 'repos/{owner}/{repo}/actions/policies' --input - <<'JSON'
{
  "name": "Allow pull_request_target for the review-loop gate",
  "enforcement": "active",
  "conditions": {
    "workflow_path": {
      "include": [".github/workflows/review-loop-gate.yml"],
      "exclude": []
    }
  },
  "rules": [
    {
      "type": "restrict_action_events",
      "parameters": {
        "allowed_events": [
          "pull_request_target",
          "issue_comment",
          "check_run",
          "workflow_run",
          "schedule",
          "workflow_dispatch"
        ]
      }
    }
  ]
}
JSON
```

This needs admin rights. In the web interface, policies are in the settings of
the repository under "Actions" and "Policies". See
[Securely using pull_request_target](https://docs.github.com/en/actions/reference/security/securely-using-pull_request_target)
for the background.

Then require the status check `review-loop/ready (main)` for the branch
`main` in branch protection or a ruleset, together with your CI checks: the
gate doesn't count the checks, it is one itself. Until the first run, the
check isn't listed to pick from.

Inputs of the action, all optional:

- `bot`, `waive`, `clean-streak`, `max-reviews`, `context`, `target-url`
  and `dry-run`:
  like the options of `rlp gate`, lists comma-separated. `target-url`
  defaults to the workflow run.
- `request: true`: ask the required bots that aren't done with the head for
  a review, like `rlp gate --request`. Grant `issues: write` and
  `pull-requests: write` then. Some bots ignore requests from other bots,
  such as `github-actions[bot]`; for those, pass the token of a user in
  `request-token`.
- `request-token`: the token to ask the bots with. It needs to write issues
  and pull requests, and `token` then doesn't. The status is still set with
  `token`, so a ruleset that accepts the check only from GitHub Actions
  keeps counting it.
- `pull-request`: the number of the pull request. By default the pull
  requests of the event; for a check run or workflow run of a fork, the
  open pull requests with its head.
- `all-open: true`: every open pull request.
- `version`: the `rlp` release, such as `v1.2.3`, or `v1` for the latest
  release of a major version. By default the tag the action is used by;
  pinned to a commit, set it.
- `token`: by default the token of the workflow.

What a pull request can't change:

- The configuration comes from `.github/review-loop.toml` of the base
  branch.
- On github.com, the built-in bots are recognized by their account IDs, so
  an account named like a bot doesn't count, and a comment of a bot that
  someone else edited last is not the bot's.
- A label that switches a bot on or off counts only if the account that
  added it last has write access.

## Coding agents

A coding agent can run the whole loop: watch the pull request, fix or reject
each new finding and stop when it is ready. The instructions for that are in
[`skills/pr-review-loop/SKILL.md`](https://github.com/udondan/review-loop/blob/main/skills/pr-review-loop/SKILL.md).

- For Claude Code, install the plugin (see below), which brings the skill.
- For Codex, install the plugin (see below), which brings the skill and the
  MCP server.
- For another agent that reads skills, copy the folder
  `skills/pr-review-loop` into its skills folder, for example
  `.claude/skills/` in a repository.
- For any other agent, add the instructions to the file it reads, for example
  `rlp agent-instructions >> AGENTS.md`. They are the same as the skill's,
  without its front matter.

### Installing the plugins

The plugins come with `rlp`, so a plugin always matches the `rlp` that runs
it. `rlp plugin install` writes them to a folder of `rlp` (`plugin` in its
data directory, such as `~/.local/share/review-loop` on Linux and
`~/Library/Application Support/review-loop` on macOS) and installs the plugin
from there with the CLI of the agent or editor, `claude`, `codex` or `code`:

```sh
rlp plugin install claude   # Claude Code
rlp plugin install codex    # Codex
rlp plugin install vscode   # VS Code
```

Restart the sessions of the agent, or reload the windows of VS Code, to load
the plugin. The first time a newer
`rlp` runs, for example after `brew upgrade udondan/software/review-loop` or
`cargo install review-loop`, it writes the folder anew and updates the
plugin in every agent that has it, and says so on stderr. `rlp plugin update`
does the same at any time; it also moves a plugin installed from the
marketplace on GitHub to the folder of `rlp`.

### Claude Code plugin

The plugin brings the skill, a line above the prompt for each open pull
request the session works on, and a pane, "Review loop".

![Three pull requests above the prompt of Claude Code, each with its checks, its merge state and its bots](https://raw.githubusercontent.com/udondan/review-loop/main/docs/images/claude-band.png)

A line shows the
number of the pull request and its title, which gives way where the line is
too narrow, then badges: the checks of the head, as counts of failed 🔴, running 🟡 and
passed 🟢 ones; what keeps the pull request from a merge, by signs (💥 a
conflict, ⏬ behind its base, 💬 open threads of people), or `✓ ready`; then
each active bot with a sign for its state for the head and its open
findings, for example `codex ✓`, `codex ✗ 2` or `claude ⏳`. A badge is
green when done, yellow while waiting and red when something failed. The
pane explains the signs below its tabs. With several lines, the badges stand
in columns: the checks, the merge state, then a
bot by its name, so a bot a line lacks leaves a gap there. The session works on a pull request once a call of `rlp` names it, also
after a resume, such as a reload of VS Code;
until one does, the line is the pull request of `gh pr view` in its folder. A
pull request merged or closed while the session works on it stays, with the
badge `merged` or `closed`, until you remove it in the band or the pane; the option
`keepMerged` changes that (see below). In an interactive session, the
band looks every 1.5 seconds at the time of each pull request's stamp file,
which asks neither `rlp` nor GitHub. As soon as any `rlp` command, such as a
running `rlp watch`, kept something new of a pull request, its line
refreshes from what that command read, without asking GitHub again. Only the
pull request the pane shows is also read from GitHub (`rlp ready --max-age 120`),
after a call of `rlp` that names it and once it is 130 seconds old. The others
show what `rlp` keeps of them, and every five minutes the band asks whether
their state changed, which GitHub doesn't count against the rate limit if it
did not. So a merge, a closing or a push without `rlp`, such as on the
website, shows within minutes; anything else, such as a check that is done,
shows once you choose the pull request or a command of `rlp` reads it. When the rate limit is used up, the lines keep their state,
and one below them says when the band reads again.

The button `➜]` at the end of a line, or `/rlp`, opens the pane:

![The pane: the pull requests, and below them the findings of the one chosen, each with its bot, its place and how it was handled](https://raw.githubusercontent.com/udondan/review-loop/main/docs/images/claude-pane.png)

Next to the button,
a merged or closed pull request has a gray ✕, which removes it from the band
and the pane. The pane lists the
pull requests, each a button with its number and title that shows it in the
pane, and next to it `↗`, which opens it on GitHub in your
browser. In a terminal, a click on the number in the band, on a failed check or
on the place of a finding opens its page as well. Where the session can't reach
your browser, such as over SSH, these are links that the terminal opens itself,
often with Cmd or Ctrl held. A title too long for the
pane is cut. The open pane
stays on its pull request while new ones join, also once it is merged or
closed, until you choose another or remove it; until you choose one, the pane
opens on the newest. Merged and closed ones come last in the list, each with
the same ✕ as in the band. Their findings and bots
stay to look at, but their bots can't be switched. Below the list, badges
spell out what keeps the pull request from a merge. The
pane has three tabs, each with the counts of its rows by color. **Checks** lists every check of the head (failed, running,
passed, skipped), a failed one linked to its run. **Findings** lists every
finding with its bot and place: open, fixed with its commit, rejected with
its reason or answered by a rule, and how often it came back. It reads them
with `rlp report <pr> --max-age 120`. **Bots** lists
every bot with how it reviewed the pull request: whether it is on, its state,
its review rounds and how each ended (clean, with findings, over quota,
failed, declined), how many are pending, and how many findings it raised.
It reads them with `rlp bots <pr>` only while it is open. Its buttons switch a bot
on or off with `rlp bots on` or `rlp bots off`, and a running
`rlp watch` without `--bot` follows at its next poll; one started with
`--bot` keeps the bots it was given until it is started again. The press
writes the local file of the checkout (`--local`), starting from the bots
active without it, so other repositories keep their bots: for a pull request
of any remote of the checkout, such as a fork's `origin` and its `upstream`.
For a pull request of another repository, it writes your configuration
(`--global`), which counts for every repository without a choice of its own.
While `git` can't tell the remotes of the checkout, the press writes nothing
and says so. Until you choose a tab, the pane opens the one that shows what
keeps the pull request from being ready: Checks for a failed check, Findings
for an open finding or thread and for a merged or closed pull request, else
Bots. Its last line names the versions of the plugin and of
`rlp`, in red when they differ; the button `legend` next to them unfolds what
the signs mean.

The option `keepMerged` says how long merged and closed pull requests stay:
`manual`, the default, until you remove them, a whole number for that many
minutes, or `0` for not at all. Set it for the plugin in `/plugin`, or in your
`~/.claude/settings.json`:

```json
{
  "pluginConfigs": {
    "review-loop@review-loop": { "options": { "keepMerged": "5" } }
  }
}
```

In VS Code, the button `➜]` and `/rlp` open the
[VS Code extension](#vs-code-extension) instead of the pane, where it is active
in the window of the session. The lines above the prompt stay. If the
extension doesn't react within a second, the pane opens. In a terminal of
[cmux](#cmux), they open the overview in the Dock in the same way. Set the
option `pane` to `claude` to always open the pane.

The plugin needs `rlp`,
`gh` and `git` on the `PATH`. Install it with `rlp plugin install claude`
(see [Installing the plugins](#installing-the-plugins)).

### VS Code extension

The extension shows the pull requests of a whole window at once, in a view of
the sidebar or, with the button at its top, in an editor tab: those of the
branches checked out in any worktree of the open folders, and those an agent
session worked on with `rlp` there (see `rlp recent`), each once, however many
worktrees and sessions use it. It works with any agent, or none.

![The overview in an editor tab: the pull requests of the window, and the findings of the one chosen beside them](https://raw.githubusercontent.com/udondan/review-loop/main/docs/images/vscode-tab.png)

Each pull request has a card with its number, in the color of how it stands,
its title, its sessions and worktrees, and the badges of the Claude Code
plugin: its checks, what keeps it from a merge or `✓ ready`, and its bots; or
`merged` or `closed` alone. Below the cards, or beside them where there is room, three tabs show
the **Checks**, **Findings** and **Bots** of the one chosen, and the Bots tab
switches bots on and off: for a pull request with its labels, and without one
for the checkout:

![The overview in the sidebar: the pull requests, and below them the bots of the one chosen, each with a button that switches it](https://raw.githubusercontent.com/udondan/review-loop/main/docs/images/vscode-sidebar.png)

A click opens a check, a pull request, a worktree, or the chat or terminal of a
Claude Code session. Of a finding, its text and its bot open it on GitHub, and
its place opens the file in the worktree.
The status bar counts the pull requests by their status. The command "Review
loop: Show sample data" shows invented ones in every state.

It reads with `rlp`, so it shares what any `rlp` command read, and refreshes as
soon as one reads something new. While you look at it, it also reads what is
over two minutes old from GitHub. What it shows is kept in the store of `rlp`
for 30 days, so a reload shows it at once. From Claude Code it reads
the names and states of its running sessions (`~/.claude/sessions`), if there
are any.

A merged or closed pull request stays while its session runs, or for a day
after other work on it, until you remove it with its ✕. The setting
`reviewLoop.keepMerged` takes a number of minutes instead, or `0` for not at
all; `reviewLoop.rlpPath` names the `rlp` to run.

The Claude Code plugin opens the extension instead of its own pane. To find
it, the extension notes the ID of its process in `~/.cache/review-loop/vscode`
while it runs, and the plugin writes there which pull request to show.

The extension needs `rlp`, `gh` and `git` on the `PATH`. Install it with
`rlp plugin install vscode`, which needs the command `code` on the `PATH`.

### cmux

In [cmux](https://cmux.com), `rlp open` shows the same overview in the Dock of
the window: the pull requests of the folders of all its workspaces. There is
nothing to install beside `rlp`, `gh` and `git`. Run it in a terminal of cmux,
or press the button `➜]` or type `/rlp` in Claude Code there. Once it is open,
both bring its tab to the front.

![A window of cmux: Claude Code on the left, and the overview of its pull requests in the Dock on the right](https://raw.githubusercontent.com/udondan/review-loop/main/docs/images/cmux.png)

A click on a file opens it in cmux, one on a worktree its workspace or a new
one, and one on a session of Claude Code its terminal. Pages open in your
browser. In a Dock with other tabs, the overview gets a half of its own.

A small server on your machine serves the page to cmux, one for each window.
It starts with `rlp open` and ends by itself half a minute after you close the
tab or the window. After a restart of cmux, an open tab stays empty until the
next `rlp open`.

### Codex plugin

The plugin brings the skill and the MCP server (see below): Codex starts
`rlp mcp` and gets the commands as tools, such as `rlp_watch`, which returns
after each change. Codex has no place for a pane, so the plugin has none. It
needs `rlp` on the `PATH` and a GitHub token for it, from `gh auth login` or
`GH_TOKEN`. Install it with `rlp plugin install codex` (see
[Installing the plugins](#installing-the-plugins)).

## MCP server

`rlp mcp` serves the commands as tools to an MCP client on stdin and stdout,
for agents that use MCP instead of the shell. Add it to the client, for
example to Claude Code:

```sh
claude mcp add review-loop -- rlp mcp
```

| Tool               | Does                                                          |
| ------------------ | ------------------------------------------------------------- |
| `rlp_status`       | What each bot came to for the head, and the open threads      |
| `rlp_request`      | Asks the bots for a review of the head                        |
| `rlp_check`        | Answers repeats of rejected findings and findings a rule covers |
| `rlp_reject`       | Rejects a finding: reply, resolve, record                     |
| `rlp_fixed`        | Marks a finding as fixed in a pushed commit                   |
| `rlp_record`       | Records findings rejected by hand, without writing to GitHub  |
| `rlp_ready`        | Whether the pull request is ready to merge, and what it waits for |
| `rlp_watch`        | Waits for the next changes of the pull request                |
| `rlp_merge`        | Merges the pull request if it is ready                        |
| `rlp_report`       | How the findings were handled                                 |
| `rlp_list`         | The recorded findings                                         |
| `rlp_rule_list`    | The rules                                                     |
| `rlp_rule_add`     | Adds a rule                                                   |
| `rlp_rule_promote` | Turns a rejected finding into a rule                          |
| `rlp_rule_remove`  | Removes a rule                                                |

The tools return the JSON that `--json` prints. They read the configuration
for each call, like the commands. `rlp_watch` can't wait for hours like
`rlp watch`: it returns as soon as something changed, after `timeout_secs`
(default 300) at the latest, and the next call for the same pull request
reports only what changed since. Call it again until `end` is `ready`,
`declined` or `closed`.

### Docker

The image runs `rlp`; without a command it starts the MCP server. A container
has no `gh`, so the token comes from `GH_TOKEN`. The configuration, the rules
and the recorded findings are kept in `/data`; a volume keeps them between
runs.

```sh
docker run --rm -i -e GH_TOKEN -v review-loop:/data udondan/review-loop
```

The image is listed in the [MCP Registry](https://registry.modelcontextprotocol.io/)
as `io.github.udondan/review-loop`.

`mise run docker-build` builds the image from source. For the Docker MCP
Toolkit, `mise run docker` builds it and adds
[docker-mcp.yml](https://github.com/udondan/review-loop/blob/main/docker-mcp.yml)
to the profile `review-loop`. Set the secret `review-loop.token` with
`docker mcp secret set`.

## Configuration

`rlp` reads its configuration from TOML files. Each overrides the one before,
key by key:

1. the built-in defaults,
2. `config.toml` in your configuration directory (`~/.config/review-loop` on
   Linux, `~/Library/Application Support/review-loop` on macOS), or the file
   given with `--config`,
3. `.github/review-loop.toml` in the repository you run `rlp` in. It may only
   set `bots`, `replies` and `ready`. `rlp` leaves out `ready` and of a bot
   `enabled`, `logins`, `ids`, `checks`, `outcome`, `working`, `took_part`, `ready` and `request`:
   only `rlp gate` reads them, from the base branch, see above. So a
   repository can't choose the command that prints your token, what
   `request` writes, or when `ready` counts a bot as done. Of `ready`, every
   command that shows or checks a pull request reads `bots`,
   `waive_authors`, `waive_branches` and `updates_branches`, also from the
   base branch, so it waits for the same bots as the gate.

```toml
[forge.github]
api_url = "https://api.github.com"   # GitHub Enterprise: https://host/api/v3
# Prints the token when GH_TOKEN and GITHUB_TOKEN are not set. For GitHub
# Enterprise: ["gh", "auth", "token", "--hostname", "host"]
token_command = ["gh", "auth", "token"]

[store]
# Where the records are kept. Default: the platform's state directory
# (~/.local/state/review-loop on Linux) or its local data directory.
dir = "/path/to/records"

[llm]
# none (default): only findings with the same text are repeats.
template = "none"
timeout_secs = 300

# Claude Code, without tools, MCP servers or a saved session:
# template = "claude-cli"
# model = "sonnet"          # default: the model the CLI uses
# max_budget_usd = 0.5      # default: no limit

# Any other command. It gets the prompt on standard input and prints JSON;
# {schema} in an argument becomes the JSON schema of the answer, and
# output_pointer is where the answer is in the printed JSON ("" for all of it).
# template = "command"
# command = ["my-model", "--schema", "{schema}"]
# output_pointer = ""

[ready]
# The active bots, see "Choosing the bots". Empty: the bots that took part,
# and those with ready.required = true.
bots = []                            # e.g. ["codex", "coderabbit"]
# A pull request with this label waits for the bot, on top of the active
# bots; {bot} is its name. Empty: no label switches a bot on.
on_label = "rlp:{bot}:on"
# A pull request with this label does not wait for the bot and doesn't ask
# it; it wins over on_label. Empty: no label switches a bot off.
off_label = "rlp:{bot}:off"
# The pull requests of these accounts wait for no bot, by login.
waive_authors = []                   # e.g. ["renovate[bot]"]
# The pull requests from these branches of the repository wait for no bot;
# * matches any text. A pull request from a fork never matches.
waive_branches = []                  # e.g. ["release-please--*"]
# Whether the repository brings a pull request that is behind its base up
# to date by itself, such as with a workflow or a merge queue. `ready` and
# `watch` then print BEHIND updating instead of BEHIND, so nobody else
# updates the branch at the same time. A pull request from a fork still
# gets BEHIND: the repository can't push to it.
updates_branches = false

[merge]
# How `rlp merge` merges: squash, merge, rebase, or auto (default) for the
# first of them that the repository allows.
method = "auto"

[watch]
interval_secs = 60
# Poll this often while at most one check or review is outstanding.
settle_interval_secs = 15
# Ask the bots for a review of each head, like `rlp watch --request`.
request = false

[request]
# Ask a bot again that was asked by comment and has no result for the head
# after this many seconds. 0: never ask again.
retry_secs = 3600

[fixed]
# Wait this many seconds for a pushed commit to show up in the pull request:
# GitHub adds it with a short delay. 0: no waiting.
wait_secs = 10

[replies]
rejected = "{reason}"
repeat = "Same as {url}: {reason}"
fixed = "Fixed in {sha}.{note}"
# A fix recorded with the wrong commit, corrected with `fixed --amend`.
amended = "Correction: fixed in {sha}, not in {wrong}.{note}"
# A reply to a comment on the conversation.
# Keep {url}: the link shows that the comment has an answer.
comment = "{url}\n\n{reply}"
# A reply to one of several findings in a review or comment.
part = "{url}\n\n> {title}\n\n{reply}"
# A finding that a rule covers: the reply of the rule and its ID, {rule}.
rule = "{reply}"

# Turn off a built-in bot, or add your own.
[bots.codex]
enabled = false

[bots.my-reviewer]
logins = ["my-reviewer[bot]"]
# On github.com: the numeric account IDs (`gh api users/my-reviewer%5Bbot%5D
# --jq .id`). With them, a person whose login looks like the bot's doesn't
# count as the bot. Elsewhere, and without them, the login decides.
ids = [123456789]
# Only for an app that also comments for other reasons: the comments and
# reviews that show that it reviews the pull request. Default: all.
took_part = { body_regex = "<!-- my-review -->" }
# Check runs that report for the bot although another app runs them, such
# as the job of a workflow that runs the bot in GitHub Actions: they count
# as the bot's checks, the messages of their annotations at the end of
# their summary. While such a run runs, the bot reviews; one that was
# skipped means that the bot declined to review the commit.
checks = ["My Review"]
[bots.my-reviewer.issue_comments]
# Comments of the bot that match are no findings.
not_finding = { any = [{ body_regex = "^## Summary" }] }

# Reviews (in = "reviews") or comments (in = "issue_comments") with several
# findings. `item` matches one finding each, with the named groups `text`
# and optionally `title`, `path` and `line`. With `section`, items are only
# searched in the group `body` of each section, whose group `path` applies to
# its items. `when` limits the rule to matching bodies; `unquote = true`
# removes the `>` of quoted lines first.
[[bots.my-reviewer.split]]
in = "reviews"
when = { body_regex = "Other findings" }
item = '(?m)^- `(?P<path>[^`:]+):(?P<line>\d+)` (?P<text>.+)$'

# How the bot reports a result, for `status`. The first matching rule
# decides. `state` is clean, findings, quota, error or declined. The group `commit` of
# the optional `commit` pattern names the reviewed commit; without it, a
# review counts for the commit it was made on. `in` is reviews,
# issue_comments or checks: the completed check runs of the bot's app, as
# text with the name, the title and the summary on one line each. A result
# with `fallback = true` only counts while the bot has no other `clean` or
# `findings` for the head. With `needs_finding = true`, an issue comment with
# the state findings is a finding itself if the bot opened no review thread
# on the reviewed commit.
# A comment or review that someone else changed last is not the bot's.
[[bots.my-reviewer.outcome]]
in = "issue_comments"
when = { body_regex = "No issues found" }
state = "clean"
commit = 'Reviewed commit: (?P<commit>[0-9a-f]+)'

[[bots.my-reviewer.outcome]]
in = "checks"
when = { body_regex = '^My Review\nFinished' }
state = "clean"
fallback = true

# What shows that the bot reviews the head before its result comes, so
# `status` says `reviewing` instead of `waiting`. `in` is reviews,
# issue_comments or checks; for checks, the runs of the bot's app that have
# not completed. A comment counts for the head if it was changed after the
# head was committed, or, with `commit`, if the commit it names is the head.
[[bots.my-reviewer.working]]
in = "checks"
when = { body_regex = '^My Review\nReview in progress' }

# How `request` asks the bot for a review. mode is auto (default: it reviews
# every push by itself), off, comment, reviewer or label.
[bots.my-reviewer.request]
mode = "comment"
comment = "@my-reviewer review"
# mode = "reviewer"
# reviewer = "my-reviewer[bot]"
# mode = "label"
# label = "review"

# When `ready` waits for the bot. required: true or false; default: see
# above. clean_streak: how many results for the head it needs (default 1).
# max_reviews: how many reviews of the pull request it gets at most, at
# least 1 (default: no limit).
# on_declined: block (default) keeps the pull request from being ready when
# the bot declined the head; skip leaves the bot out then. same_changes: a
# result for an earlier commit that changes the same counts for the head
# (default true). waive_forks: pull requests from forks don't wait for the
# bot (default false).
[bots.my-reviewer.ready]
required = true
clean_streak = 1
# max_reviews = 3
on_declined = "block"
same_changes = true
waive_forks = false
```

The built-in bots are defined in
[src/bots/defaults](https://github.com/udondan/review-loop/tree/main/src/bots/defaults).

## License

[Apache-2.0](https://github.com/udondan/review-loop/blob/main/LICENSE)
