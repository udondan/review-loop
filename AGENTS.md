# AGENTS.md

Instructions for coding agents working on this repository.

review-loop (`rlp`) is an open source tool for many users. Nothing in it may
be tailored to one person's habits: where people work differently, make it
configurable with a neutral default.

## Layout

- `src/main.rs` only calls `review_loop::cli::run`; all logic lives in the
  library, so tests can drive it without a process.
- Bot-specific texts, markers and reactions belong in the adapter
  configuration (`src/bots/defaults/*.toml`), never in code.

## Rules

- Follow [CONTRIBUTING.md](CONTRIBUTING.md): exact dependency versions, 100 %
  coverage, Conventional Commits (`fix:` only for bugs in `rlp`, `chore:` for
  tooling, CI and tests, `build(deps):` for shipped dependencies).
- Run `mise run lint` and `mise run test` before you commit.
- Tests never reach GitHub or a language model.
- In `README.md`, every link and image uses an absolute `https://` URL,
  because crates.io renders it outside the repository.
- Before you change how the Claude Code plugin looks (band, pane, badges,
  buttons, texts), build a preview plugin first: a separate mod with sample
  data, outside this repository, that shows the new look and reacts to its
  buttons. Implement the change, and push it, only after the user accepted the
  preview. If the look changes again later, such as after a review finding,
  show a new preview first.

## Documentation

- When a change touches what the docs describe, update every document that
  describes it in the same change: README.md, SECURITY.md,
  skills/pr-review-loop/SKILL.md and DOCKERHUB.md (see CONTRIBUTING.md).
- DOCKERHUB.md is the page on Docker Hub, set by the publish workflow on
  every release. Keep its quick start, MCP tools, commands, variables and
  tags in step with the README. Docker Hub takes at most 25,000 bytes, and
  every link must be an absolute URL.
