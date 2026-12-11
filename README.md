# review-loop

[![Test](https://github.com/udondan/review-loop/actions/workflows/test.yml/badge.svg?branch=main)](https://github.com/udondan/review-loop/actions/workflows/test.yml?query=branch%3Amain)
[![Coverage](https://codecov.io/gh/udondan/review-loop/graph/badge.svg)](https://codecov.io/gh/udondan/review-loop)
[![License](https://img.shields.io/github/license/udondan/review-loop)](https://github.com/udondan/review-loop/blob/main/LICENSE)

`rlp` helps you work through the findings that AI review bots leave on pull
requests: Codex, Sourcery, CodeRabbit, Copilot, Gemini, Claude, Cursor
Bugbot, Greptile, Qodo, cubic and others.

Bots raise the same finding again after it was answered. review-loop records
every finding you reject or fix, recognizes it when it comes back and answers
it with the earlier reason, so a review loop ends instead of going in circles.

> [!NOTE]
> review-loop is in early development. So far it only lists the findings it
> has recorded; the planned commands are still to come.

## Planned

- `rlp reject` and `rlp fixed`: answer a finding, resolve its thread and
  record the decision.
- `rlp check`: find the open findings that repeat a rejected one, exactly or,
  with a language model you configure, by meaning.
- Bot adapters as configuration: how a bot is recognized and what counts as a
  finding is data, not code, so new bots and changed formats need no release.
- Replies from templates you can change.

## Usage

```sh
rlp list owner/repo#123     # the recorded findings of a pull request
rlp list <url> --json       # the same as JSON lines
```

A pull request is given as `owner/repo#123`, `github:owner/repo#123` or its
URL.

## Configuration

`rlp` reads its configuration from TOML files. Each overrides the one before,
key by key:

1. the built-in defaults,
2. `config.toml` in your configuration directory (`~/.config/review-loop` on
   Linux, `~/Library/Application Support/review-loop` on macOS), or the file
   given with `--config`,
3. `.github/review-loop.toml` in the repository you run `rlp` in. It may only
   set `bots` and `replies`.

```toml
[store]
# Where the records are kept. Default: the platform's state directory
# (~/.local/state/review-loop on Linux) or its local data directory.
dir = "/path/to/records"

[replies]
rejected = "{reason}"
repeat = "Same as {url}: {reason}"
fixed = "Fixed in {sha}.{note}"

# Turn off a built-in bot, or add your own.
[bots.codex]
enabled = false

[bots.my-reviewer]
logins = ["my-reviewer[bot]"]
[bots.my-reviewer.issue_comments]
# Comments of the bot that match are no findings.
not_finding = { any = [{ body_regex = "^## Summary" }] }
```

The built-in bots are defined in
[src/bots/defaults](https://github.com/udondan/review-loop/tree/main/src/bots/defaults).

## License

[Apache-2.0](https://github.com/udondan/review-loop/blob/main/LICENSE)
