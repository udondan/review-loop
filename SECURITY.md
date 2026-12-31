# Security

## Reporting a vulnerability

Please report vulnerabilities privately through
[GitHub's private vulnerability reporting](https://github.com/udondan/review-loop/security/advisories/new),
not in a public issue.

## Design

- `rlp` runs locally. It talks to GitHub with your own token and sends it
  nowhere else.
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
