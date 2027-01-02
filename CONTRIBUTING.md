# Contributing

Thanks for helping with review-loop. Issues and pull requests are welcome.

## Setup

You need the current stable Rust through [rustup](https://rustup.rs) and
[mise](https://mise.jdx.dev) for the tools that lint the workflows.

```sh
mise install
mise run hooks   # installs the pre-commit and pre-push hooks
```

The pre-commit hook runs [qlty](https://docs.qlty.sh/cli/quickstart),
`cargo fmt` and, when workflows change, actionlint and zizmor. The pre-push
hook measures the coverage of your changes in a Linux container with Docker;
set `RLP_COVERAGE=native` to measure with the local toolchain instead.

## Checks

```sh
mise run lint       # cargo fmt --check and clippy with warnings as errors
mise run test       # all tests
mise run coverage   # every changed line must be covered
mise run plugin     # the Claude Code plugin under hooks/, with the claude CLI
mise run vscode     # the VS Code extension under vscode/
```

- **Coverage is 100 %**, for the project and for every pull request. Code
  that can't be tested goes into `ignore` in `codecov.yml` and `IGNORED` in
  `scripts/patch-coverage.py`, with a reason.
- Tests never talk to GitHub or a language model. They use recorded fixtures
  under `tests/fixtures/`, mocked HTTP servers and stub commands.
- Dependencies in `Cargo.toml` use exact versions (`=x.y.z`).

A debug build (`cargo build`, `cargo run`) leaves the plugins installed in your
agents alone. To try its plugin, run `rlp plugin update` with that build. A
release build updates them like a released `rlp`.

The tool list of the MCP server is checked against
`tests/data/mcp-tools.json`. After changing tools, rewrite it and review the
difference:

```sh
RLP_UPDATE_GOLDEN=1 cargo test --test mcp
```

The `tdqs` job of CI lints that tool list with
[mcp-tdqs](https://www.npmjs.com/package/mcp-tdqs), the deterministic checks
of Glama's Tool Definition Quality Score, in the version of `mise.toml`.
Warnings fail it. Locally:

```sh
mise exec -- tdqs lint --file tests/data/mcp-tools.json --fail-on warning
```

## Commits and pull requests

Pull requests are squash-merged, and their title becomes the commit message.
It follows [Conventional Commits](https://www.conventionalcommits.org), which
release-please turns into the changelog:

- `feat:` for new behaviour of `rlp`.
- `fix:` only for a bug in `rlp` itself.
- `build(deps):` for updates of dependencies that ship with `rlp`.
- `chore:` for everything else: CI, tooling, dev dependencies, tests, docs.

## Documentation

Keep these in step with the code they describe: the
[README](README.md)
(commands, MCP tools, configuration, the GitHub Action),
[SECURITY.md](SECURITY.md), the agent skill in
[skills/pr-review-loop/SKILL.md](skills/pr-review-loop/SKILL.md) and the
Docker Hub page in [DOCKERHUB.md](DOCKERHUB.md) (quick start, MCP tools,
commands, variables, tags; at most 25,000 bytes, absolute links only).

## Bot adapters

How a review bot is recognized and which of its comments are findings lives in
`src/bots/defaults/*.toml`, not in code. When a bot changes its format, change
the adapter and add a fixture recorded from a public pull request of a
repository with a permissive license.
