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
- A repository's `.github/review-loop.toml` may only set the bot adapters
  and the reply templates. Which commands run and where records are written
  is up to your own configuration, never to a repository you cloned.
- A configured language model runs as a command you choose, in an empty
  temporary directory.
