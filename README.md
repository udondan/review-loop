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
> review-loop is in early development and does nothing useful yet.

## Planned

- `rlp reject` and `rlp fixed`: answer a finding, resolve its thread and
  record the decision.
- `rlp check`: find the open findings that repeat a rejected one, exactly or,
  with a language model you configure, by meaning.
- Bot adapters as configuration: how a bot is recognized and what counts as a
  finding is data, not code, so new bots and changed formats need no release.
- Replies from templates you can change.

## License

[Apache-2.0](https://github.com/udondan/review-loop/blob/main/LICENSE)
