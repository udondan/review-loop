# review-loop

`rlp` helps you work through the findings that AI review bots leave on pull
requests: Codex, Sourcery, CodeRabbit, Copilot, Gemini, Claude, Cursor
Bugbot, Greptile, Graphite, Qodo, cubic and others.

Bots raise the same finding again after it was answered. review-loop records
every finding you reject or fix, recognizes it when it comes back and answers
it with the earlier reason, so a review loop ends instead of going in circles.

This image runs `rlp`. Without a command it starts the MCP server, for agents
that use MCP instead of the shell.

- Source, documentation and issues: [github.com/udondan/review-loop](https://github.com/udondan/review-loop)
- Binaries for Linux, macOS and Windows: [GitHub releases](https://github.com/udondan/review-loop/releases)
- Crate: [crates.io/crates/review-loop](https://crates.io/crates/review-loop)
- Homebrew: `brew install udondan/software/review-loop`
- [MCP Registry](https://registry.modelcontextprotocol.io/): `io.github.udondan/review-loop`

> review-loop is in early development. Its commands and file formats may still
> change.

## Quick start

A container has no `gh`, so the GitHub token comes from `GH_TOKEN` (or
`GITHUB_TOKEN`). The configuration, the rules and the recorded findings are
kept in `/data`; a volume keeps them between runs.

```sh
export GH_TOKEN=...   # can read the pull requests and comment on them

# Whether a pull request is ready to merge: READY or NOT_READY.
docker run --rm -e GH_TOKEN -v review-loop:/data udondan/review-loop ready owner/repo#123

# What each bot came to for the head, and the open review threads.
docker run --rm -e GH_TOKEN -v review-loop:/data udondan/review-loop status owner/repo#123
```

## MCP server

Without a command, the image serves the commands of `rlp` as tools to an MCP
client on stdin and stdout. Add it to the client, for example to Claude Code:

```sh
claude mcp add review-loop -- docker run --rm -i -e GH_TOKEN -v review-loop:/data udondan/review-loop
```

Other clients take the same command:

```json
{
  "mcpServers": {
    "review-loop": {
      "command": "docker",
      "args": ["run", "--rm", "-i", "-e", "GH_TOKEN", "-v", "review-loop:/data", "udondan/review-loop"],
      "env": { "GH_TOKEN": "<token>" }
    }
  }
}
```

The image carries the labels of the Docker MCP Toolkit. The repository has a
[catalog entry](https://github.com/udondan/review-loop/blob/main/docker-mcp.yml)
for the profile `review-loop`; set the secret `review-loop.token` with
`docker mcp secret set`.

| Tool               | Does                                                              |
| ------------------ | ----------------------------------------------------------------- |
| `rlp_status`       | What each bot came to for the head, and the open threads          |
| `rlp_request`      | Asks the bots for a review of the head                            |
| `rlp_check`        | Answers repeats of rejected findings and findings a rule covers   |
| `rlp_reject`       | Rejects a finding: reply, resolve, record                         |
| `rlp_fixed`        | Marks a finding as fixed in a pushed commit                       |
| `rlp_record`       | Records findings rejected by hand, without writing to GitHub      |
| `rlp_ready`        | Whether the pull request is ready to merge, and what it waits for |
| `rlp_watch`        | Waits for the next changes of the pull request                    |
| `rlp_merge`        | Merges the pull request if it is ready                            |
| `rlp_report`       | How the findings were handled                                     |
| `rlp_list`         | The recorded findings                                             |
| `rlp_rule_list`    | The rules                                                         |
| `rlp_rule_add`     | Adds a rule                                                       |
| `rlp_rule_promote` | Turns a rejected finding into a rule                              |
| `rlp_rule_remove`  | Removes a rule                                                    |

The tools return the JSON that `--json` prints. `rlp_watch` returns as soon as
something changed, after `timeout_secs` (default 300) at the latest; call it
again until `end` is `ready`, `declined` or `closed`.

## Commands

Any command of `rlp` runs as `docker run ... udondan/review-loop <command>`:

| Command                    | Does                                                                     |
| -------------------------- | ------------------------------------------------------------------------ |
| `reject <pr> <id>`         | Replies with the reason, resolves the thread and records the rejection   |
| `fixed <pr> <id>`          | Replies with the commit of the fix, resolves the thread and records it   |
| `record <pr> <id>...`      | Records findings answered by hand, without writing to GitHub             |
| `check <pr>`               | Answers repeats of rejected findings and findings a rule covers          |
| `rule add/promote/list/rm` | Rules: kinds of findings answered the same way on every pull request     |
| `list <pr>`                | The recorded findings of a pull request                                  |
| `status <pr>`              | What each bot came to for the head, and the open review threads          |
| `request <pr>`             | Asks the bots for a review of the head                                   |
| `ready <pr>`               | Whether the pull request is ready to merge: `READY` or `NOT_READY`       |
| `waive <pr> <bot>`         | Stops waiting for a bot on this pull request                             |
| `merge <pr>`               | Merges the pull request, only if it is ready and only the checked head   |
| `watch <pr>`               | Watches the pull request until it is ready, closed or the time is up     |
| `report <pr>`              | How the findings were handled                                            |
| `recent`                   | The pull requests rlp worked on, with the directory and agent session    |
| `bots`                     | The bots and whether each is active                                      |
| `gate <pr>`                | Sets a commit status for a required check                                |
| `mcp`                      | The MCP server (the default command)                                     |

`<pr>` is `owner/repo#123` or the URL of the pull request. `--help` shows the
options of each command; the
[README](https://github.com/udondan/review-loop#usage) explains them.

## Environment variables and volume

| Name                | Meaning                                                                         |
| ------------------- | ------------------------------------------------------------------------------- |
| `GH_TOKEN`          | GitHub token; `GITHUB_TOKEN` works too                                          |
| `RLP_REQUEST_TOKEN` | Optional: `rlp gate` asks the bots with this token, as some ignore other bots   |
| `CODEX_THREAD_ID`, `CLAUDE_CODE_SESSION_ID` | Optional: the agent session, for `rlp recent`           |
| `XDG_CONFIG_HOME`   | `/data/config`: the configuration is `/data/config/review-loop/config.toml`     |
| `XDG_STATE_HOME`    | `/data/state`: the rules and the recorded findings                              |

`/data` is a volume, owned by the user `10001` the image runs as. A
`.github/review-loop.toml` in the repository you run `rlp` in adds to the
configuration; see
[Configuration](https://github.com/udondan/review-loop#configuration).

## Tags

Every release `vX.Y.Z` pushes the tags `X.Y.Z`, `X.Y` and `latest`, for
`linux/amd64` and `linux/arm64`, with an SBOM and provenance attestation.
Version tags are never pushed again.

The image is signed with cosign by the release workflow:

```sh
cosign verify udondan/review-loop \
  --certificate-identity-regexp '^https://github.com/udondan/review-loop/\.github/workflows/publish\.yml@refs/(tags/v.*|heads/main)$' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
```

## License

[Apache-2.0](https://github.com/udondan/review-loop/blob/main/LICENSE)
