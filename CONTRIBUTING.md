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
```

- **Coverage is 100 %**, for the project and for every pull request. Code
  that can't be tested goes into `ignore` in `codecov.yml` and `IGNORED` in
  `scripts/patch-coverage.py`, with a reason.
- Tests never talk to GitHub or a language model. They use recorded fixtures
  under `tests/fixtures/`, mocked HTTP servers and stub commands.
- Dependencies in `Cargo.toml` use exact versions (`=x.y.z`).

## Commits and pull requests

Pull requests are squash-merged, and their title becomes the commit message.
It follows [Conventional Commits](https://www.conventionalcommits.org), which
release-please turns into the changelog:

- `feat:` for new behaviour of `rlp`.
- `fix:` only for a bug in `rlp` itself.
- `build(deps):` for updates of dependencies that ship with `rlp`.
- `chore:` for everything else: CI, tooling, dev dependencies, tests, docs.

## Bot adapters

How a review bot is recognized and which of its comments are findings lives in
`src/bots/defaults/*.toml`, not in code. When a bot changes its format, change
the adapter and add a fixture recorded from a public pull request of a
repository with a permissive license.
