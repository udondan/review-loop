#!/usr/bin/env python3
"""Record the pull requests of tests/fixtures/sources.toml as test fixtures.

Reads with the GitHub CLI (`gh api`) and writes, per pull request, the review
threads, the conversation comments, the reviews and the checks of the bots to
tests/fixtures/github/<owner>__<repo>__<number>/. Only the fields rlp reads are
kept, and only enough of a long pull request to cover its cases: of every
bot, the first PER_BOT threads it started, comments and reviews with a body;
of people, the first PER_PERSON threads in all. People's logins become user-1,
user-2, ... (also where a body mentions them); bot logins and texts stay as
they are.

Usage: scripts/record-fixtures.py [owner/repo#number ...]
Without arguments it records every pull request of the manifest.
"""

import json
import re
import shutil
import subprocess  # nosec B404 - only runs the GitHub CLI with fixed arguments
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FIXTURES = ROOT / "tests" / "fixtures"
PER_BOT = 8
PER_PERSON = 3

THREADS_QUERY = """
query($owner: String!, $repo: String!, $number: Int!, $after: String) {
  repository(owner: $owner, name: $repo) {
    pullRequest(number: $number) {
      reviewThreads(first: 50, after: $after) {
        pageInfo { hasNextPage endCursor }
        nodes {
          id isResolved path line originalLine
          comments(first: 100) {
            nodes {
              databaseId author { __typename login } body url createdAt
              originalCommit { oid }
            }
          }
        }
      }
    }
  }
}
"""


def gh(*args):
    gh_path = shutil.which("gh")
    if gh_path is None:
        sys.exit("record-fixtures: the GitHub CLI (gh) is not installed")
    result = subprocess.run(  # nosec B603
        [gh_path, *args], check=True, capture_output=True, text=True
    )
    return json.loads(result.stdout)


def rest_list(path):
    items = []
    page = 1
    while True:
        batch = gh("api", f"{path}?per_page=100&page={page}")
        items.extend(batch)
        if len(batch) < 100:
            return items
        page += 1


def threads(owner, repo, number):
    nodes = []
    after = None
    while True:
        args = [
            "api", "graphql",
            "-f", f"query={THREADS_QUERY}",
            "-F", f"owner={owner}", "-F", f"repo={repo}", "-F", f"number={number}",
        ]
        if after:
            args += ["-f", f"after={after}"]
        page = gh(*args)["data"]["repository"]["pullRequest"]["reviewThreads"]
        nodes.extend(page["nodes"])
        if not page["pageInfo"]["hasNextPage"]:
            return nodes
        after = page["pageInfo"]["endCursor"]


def check_runs(owner, repo, number, bots):
    """The check runs the apps in bots made for the head of a pull request."""
    sha = gh("api", f"repos/{owner}/{repo}/pulls/{number}")["head"]["sha"]
    runs = []
    page = 1
    while True:
        batch = gh(
            "api",
            f"repos/{owner}/{repo}/commits/{sha}/check-runs?per_page=100&page={page}",
        )["check_runs"]
        runs.extend(batch)
        if len(batch) < 100:
            break
        page += 1
    return [
        {
            "id": r["id"],
            "name": r["name"],
            "status": r["status"],
            "conclusion": r["conclusion"],
            "html_url": r["html_url"],
            "started_at": r["started_at"],
            "completed_at": r["completed_at"],
            "app": {"slug": r["app"]["slug"]},
            "output": {
                "title": r["output"]["title"],
                "summary": r["output"]["summary"],
            },
        }
        for r in runs
        if r["app"] and r["app"]["slug"] in bots
    ]


def bot_logins():
    """The logins of the built-in bots, without the [bot] at the end."""
    logins = set()
    for file in (ROOT / "src" / "bots" / "defaults").glob("*.toml"):
        spec = tomllib.loads(file.read_text("utf-8"))
        logins.update(login.removesuffix("[bot]") for login in spec["logins"])
    return logins


class Anonymizer:
    """Replaces the logins of people with user-1, user-2, ..."""

    def __init__(self):
        self.names = {}

    def login(self, login, is_bot):
        if login is None or is_bot:
            return login
        key = login.lower()
        if key not in self.names:
            self.names[key] = f"user-{len(self.names) + 1}"
        return self.names[key]

    def text(self, body):
        for login, name in self.names.items():
            body = re.sub(
                rf"@{re.escape(login)}\b", f"@{name}", body, flags=re.IGNORECASE
            )
        return body


def thread_starter(thread):
    """The login of whoever started a thread, and whether it is a bot."""
    first = thread["comments"]["nodes"][:1]
    author = first[0]["author"] if first else None
    if author is None:
        return None, False
    return author["login"], author["__typename"] == "Bot"


def rest_author(item):
    user = item["user"]
    if user is None:
        return None, False
    return user["login"], user["type"] == "Bot"


def sample(items, author_of):
    """The first PER_BOT items of every bot, and the first PER_PERSON of people."""
    counts = {}
    kept = []
    for item in items:
        login, is_bot = author_of(item)
        key = login if is_bot else None
        limit = PER_BOT if is_bot else PER_PERSON
        if counts.get(key, 0) < limit:
            counts[key] = counts.get(key, 0) + 1
            kept.append(item)
    return kept


def rest_user(anon, user):
    if user is None:
        return None
    is_bot = user["type"] == "Bot"
    return {"login": anon.login(user["login"], is_bot), "type": user["type"]}


def record(spec):
    match = re.fullmatch(r"([\w.-]+)/([\w.-]+)#(\d+)", spec)
    if not match:
        sys.exit(f"record-fixtures: not a pull request: {spec}")
    owner, repo, number = match.group(1), match.group(2), int(match.group(3))
    anon = Anonymizer()
    raw_threads = sample(threads(owner, repo, number), thread_starter)
    raw_comments = sample(
        rest_list(f"repos/{owner}/{repo}/issues/{number}/comments"), rest_author
    )
    raw_reviews = sample(
        [
            r
            for r in rest_list(f"repos/{owner}/{repo}/pulls/{number}/reviews")
            if r["body"]
        ],
        rest_author,
    )

    # Map the logins first, so mentions of anyone are replaced in every body.
    for thread in raw_threads:
        for c in thread["comments"]["nodes"]:
            if c["author"]:
                anon.login(c["author"]["login"], c["author"]["__typename"] == "Bot")
    for item in raw_comments + raw_reviews:
        rest_user(anon, item["user"])

    def author(a):
        if a is None:
            return None
        is_bot = a["__typename"] == "Bot"
        return {"__typename": a["__typename"], "login": anon.login(a["login"], is_bot)}

    out_threads = [
        {
            "id": t["id"],
            "isResolved": t["isResolved"],
            "path": t["path"],
            "line": t["line"],
            "originalLine": t["originalLine"],
            "comments": {
                "nodes": [
                    {
                        "databaseId": c["databaseId"],
                        "author": author(c["author"]),
                        "body": anon.text(c["body"]),
                        "url": c["url"],
                        "createdAt": c["createdAt"],
                        "originalCommit": c["originalCommit"],
                    }
                    for c in t["comments"]["nodes"]
                ]
            },
        }
        for t in raw_threads
    ]
    out_comments = [
        {
            "id": c["id"],
            "user": rest_user(anon, c["user"]),
            "body": anon.text(c["body"] or ""),
            "html_url": c["html_url"],
            "created_at": c["created_at"],
            "updated_at": c["updated_at"],
        }
        for c in raw_comments
    ]
    out_reviews = [
        {
            "id": r["id"],
            "user": rest_user(anon, r["user"]),
            "body": anon.text(r["body"] or ""),
            "state": r["state"],
            "commit_id": r["commit_id"],
            "html_url": r["html_url"],
            "submitted_at": r.get("submitted_at"),
        }
        for r in raw_reviews
    ]
    out_checks = check_runs(owner, repo, number, bot_logins())
    for check in out_checks:
        for key, text in check["output"].items():
            check["output"][key] = anon.text(text or "")

    target = FIXTURES / "github" / f"{owner}__{repo}__{number}".lower()
    target.mkdir(parents=True, exist_ok=True)
    for name, data in [
        ("threads.json", out_threads),
        ("issue_comments.json", out_comments),
        ("reviews.json", out_reviews),
        ("checks.json", {"check_runs": out_checks}),
    ]:
        text = json.dumps(data, indent=2, ensure_ascii=False) + "\n"
        (target / name).write_text(text, encoding="utf-8")
    print(
        f"{spec}: {len(out_threads)} threads, {len(out_comments)} comments, "
        f"{len(out_reviews)} reviews, {len(out_checks)} checks"
    )


def main():
    specs = sys.argv[1:]
    if not specs:
        manifest = tomllib.loads((FIXTURES / "sources.toml").read_text("utf-8"))
        specs = [entry["pr"] for entry in manifest["pr"]]
    for spec in specs:
        record(spec)


if __name__ == "__main__":
    main()
