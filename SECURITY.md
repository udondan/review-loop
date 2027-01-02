# Security

## Reporting a vulnerability

Please report vulnerabilities privately through
[GitHub's private vulnerability reporting](https://github.com/udondan/review-loop/security/advisories/new),
not in a public issue.

## Design

- `rlp` runs locally. It talks to GitHub with your own token and sends it
  nowhere else.
- The store keeps, for 30 days, in which directory and in which session of
  Claude Code or Codex a command worked on a pull request, for `rlp recent`.
  It stays on your machine, and on Linux and macOS only your user can read it.
- The extension for VS Code shows what bots and people wrote only as text,
  opens only `https` pages and files inside the worktree of a finding, and
  doesn't run in a workspace you don't trust. It keeps what it shows in files
  that on Linux and macOS only your user can read.
- `rlp open` serves the same page to cmux from your machine. The server takes
  connections from this machine only, answers only to who knows the random key
  in the address of the page, and refuses requests that other web pages send.
  The key is in a file that on Linux and macOS only your user can read.
- Comments of review bots and the output of a language model are untrusted
  input. They are matched and recorded, never executed. The text `rlp` posts
  comes from your reply templates and your own reasons, never from the model.
- A repository's `.github/review-loop.toml` may only set the bot adapters,
  the reply templates and `ready`. Which commands run and where records are written
  is up to your own configuration, never to a repository you cloned.
- `ready` of a repository only counts from the base branch of a pull request,
  never from the pull request or your checkout. There, `ready.bots`,
  `ready.waive_authors` and `ready.waive_branches` decide which reviews
  `ready`, `merge` and `watch` wait for. Whoever can push to the base branch
  can therefore make a pull request ready without a review. To insist on
  reviews, name the bots with `--bot`.
- A configured language model runs as a command you choose, in an empty
  temporary directory.
