//! `reject`, `fixed` and `record` against a fake GitHub.

mod common;

use std::fs;

use common::{Setup, fixture, serve_editors, serve_fixture, threads_page};
use review_loop::store::Kind;
use serde_json::{Value, json};
use wiremock::matchers::{body_partial_json, body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const PR: &str = "octo/repo#7";

fn comment(id: u64, login: &str, body: &str) -> Value {
    json!({
        "databaseId": id, "author": { "login": login }, "body": body,
        "url": format!("https://github.com/octo/repo/pull/7#discussion_r{id}"),
        "createdAt": "2026-12-11T12:00:00Z", "originalCommit": { "oid": "c0ffee" },
    })
}

/// Thread 1 is open, thread 2 resolved, and comment 3 is on the
/// conversation.
async fn serve(server: &MockServer) {
    serve_editors(server, &[], &[]).await;
    let threads = json!([
        { "id": "T1", "isResolved": false, "path": "src/lib.rs", "line": 4, "originalLine": 3,
          "comments": { "nodes": [
              comment(1, "chatgpt-codex-connector", "Bug here."),
              comment(10, "Me", "Not a bug."),
              comment(11, "someone", "Agreed."),
          ] } },
        { "id": "T2", "isResolved": true, "path": "README.md", "line": null, "originalLine": null,
          "comments": { "nodes": [comment(2, "someone", "Typo.")] } },
    ]);
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("reviewThreads"))
        .respond_with(ResponseTemplate::new(200).set_body_json(threads_page(&threads, None)))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/issues/7/comments"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "id": 3, "user": { "login": "coderabbitai[bot]" }, "body": "Overflow finding.",
            "html_url": "https://github.com/octo/repo/pull/7#issuecomment-3",
            "created_at": "2026-12-11T12:00:00Z",
        }])))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "head": { "sha": "headsha" }, "base": { "ref": "main" } })),
        )
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/user"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "login": "me" })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7/commits"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            { "sha": "0ld" }, { "sha": "c0ffee" }, { "sha": "abc" }, { "sha": "headsha" },
        ])))
        .mount(server)
        .await;
}

async fn expect_reply(server: &MockServer, id: u64, body: &str) {
    Mock::given(method("POST"))
        .and(path(format!(
            "/repos/octo/repo/pulls/7/comments/{id}/replies"
        )))
        .and(body_partial_json(json!({ "body": body })))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": 99 })))
        .expect(1)
        .mount(server)
        .await;
}

async fn expect_resolve(server: &MockServer, thread: &str, times: u64) {
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("resolveReviewThread"))
        .and(body_partial_json(json!({ "variables": { "id": thread } })))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({ "data": { "resolveReviewThread": { "thread": { "id": thread } } } }),
        ))
        .expect(times)
        .mount(server)
        .await;
}

async fn start() -> (MockServer, Setup) {
    let server = MockServer::start().await;
    serve(&server).await;
    let setup = Setup::new(&server.uri());
    (server, setup)
}

fn err(result: anyhow::Result<String>) -> String {
    format!("{:#}", result.unwrap_err())
}

#[tokio::test]
async fn rejects_an_open_thread() {
    let (server, setup) = start().await;
    expect_reply(&server, 1, "Works as intended.").await;
    expect_resolve(&server, "T1", 1).await;
    let out = setup
        .run(&["reject", PR, "1", "--reason", "  Works as intended.\n"])
        .await
        .unwrap();
    assert_eq!(out, "REJECTED 1 src/lib.rs:4 Works as intended.\n");

    let entries = setup.store().load(&PR.parse().unwrap()).unwrap();
    assert_eq!(entries.len(), 1);
    let entry = &entries[0];
    assert_eq!(entry.kind, Kind::Rejected);
    assert_eq!(entry.bot.as_deref(), Some("codex"));
    assert_eq!(entry.author, "chatgpt-codex-connector");
    assert_eq!(entry.commit.as_deref(), Some("c0ffee"));
    assert_eq!(entry.finding, "Bug here.");

    assert_eq!(
        err(setup.run(&["reject", PR, "1", "--reason", "again"]).await),
        "finding 1 is already recorded as rejected"
    );
}

#[tokio::test]
async fn rejects_a_resolved_thread() {
    let (server, setup) = start().await;
    let reason = setup.dir.path().join("reason.txt");
    fs::write(&reason, "Intended.\n").unwrap();
    expect_reply(&server, 2, "Intended.").await;
    expect_resolve(&server, "T2", 1).await;
    let out = setup
        .run(&[
            "--json",
            "reject",
            PR,
            "2",
            "--reason-file",
            reason.to_str().unwrap(),
        ])
        .await
        .unwrap();
    let entry: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(entry["path"], "README.md");
    assert_eq!(entry["line"], Value::Null);
    assert_eq!(entry["bot"], Value::Null);
}

#[tokio::test]
async fn rejects_a_comment_on_the_conversation() {
    let (server, setup) = start().await;
    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/issues/7/comments"))
        .and(body_partial_json(json!({
            "body": "https://github.com/octo/repo/pull/7#issuecomment-3\n\nNo.",
        })))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": 98 })))
        .expect(1)
        .mount(&server)
        .await;
    let out = setup
        .run(&["reject", PR, "3", "--reason", "No."])
        .await
        .unwrap();
    assert_eq!(out, "REJECTED 3 - No.\n");
    let entries = setup.store().load(&PR.parse().unwrap()).unwrap();
    assert_eq!(entries[0].bot.as_deref(), Some("coderabbit"));
}

#[tokio::test]
async fn reports_bad_rejections() {
    let (_server, setup) = start().await;
    assert_eq!(
        err(setup.run(&["reject", PR, "10", "--reason", "x"]).await),
        "octo/repo#7 has no review thread that starts with comment 10 and no comment 10"
    );
    assert_eq!(
        err(setup.run(&["reject", PR, "1", "--reason", " "]).await),
        "the reason is empty"
    );
    assert!(
        err(setup
            .run(&["reject", PR, "1", "--reason-file", "/no/such/file"])
            .await)
        .starts_with("can't read /no/such/file")
    );
    assert!(setup.run(&["reject", PR, "1"]).await.is_err());
}

#[tokio::test]
async fn marks_a_thread_fixed_in_the_head() {
    let (server, setup) = start().await;
    expect_reply(&server, 1, "Fixed in headsha.").await;
    expect_resolve(&server, "T1", 1).await;
    let out = setup.run(&["fixed", PR, "1"]).await.unwrap();
    assert_eq!(out, "FIXED 1 src/lib.rs:4 headsha\n");
    assert_eq!(
        err(setup.run(&["fixed", PR, "1"]).await),
        "finding 1 is already recorded as fixed"
    );
}

#[tokio::test]
async fn marks_a_comment_fixed_with_a_note() {
    let (server, setup) = start().await;
    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/issues/7/comments"))
        .and(body_string_contains("Fixed in abc. Moved the check."))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": 98 })))
        .expect(1)
        .mount(&server)
        .await;
    setup
        .run(&[
            "fixed",
            PR,
            "3",
            "--sha",
            "abc",
            "--note",
            " Moved the check.\n",
        ])
        .await
        .unwrap();
    let entries = setup.store().load(&PR.parse().unwrap()).unwrap();
    assert_eq!(entries[0].kind, Kind::Fixed);
    assert_eq!(entries[0].fixed_sha.as_deref(), Some("abc"));
    assert_eq!(entries[0].reason.as_deref(), Some("Moved the check."));
}

#[tokio::test]
async fn refuses_a_fix_in_a_commit_of_another_pull_request() {
    let (_server, setup) = start().await;
    setup.configure("fixed.wait_secs = 0\n");
    assert_eq!(
        err(setup.run(&["fixed", PR, "1", "--sha", "f00"]).await),
        "commit f00 is not in octo/repo#7"
    );
    assert_eq!(
        err(setup.run(&["fixed", PR, "1", "--sha", " "]).await),
        "commit  is not in octo/repo#7"
    );
    assert_eq!(setup.store().load(&PR.parse().unwrap()).unwrap(), vec![]);
}

/// Serves how the commit `to` compares with `from`, which it is
/// `behind_by` commits behind.
async fn serve_compare(server: &MockServer, from: &str, to: &str, behind_by: u64) {
    Mock::given(method("GET"))
        .and(path(format!("/repos/octo/repo/compare/{from}...{to}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "behind_by": behind_by })))
        .mount(server)
        .await;
}

/// A fix may come in through the base branch, as on a release branch that is
/// built anew on top of it. It counts unless it was there before the finding.
#[tokio::test]
async fn takes_a_fix_from_the_base_branch() {
    let (server, setup) = start().await;
    setup.configure("fixed.wait_secs = 0\n");
    // In the head, but not in the commit the finding was raised on.
    serve_compare(&server, "ba5e", "headsha", 0).await;
    serve_compare(&server, "ba5e", "c0ffee", 2).await;
    // In both.
    serve_compare(&server, "01d", "headsha", 0).await;
    serve_compare(&server, "01d", "c0ffee", 0).await;
    // Only in the base branch, not in the head yet.
    serve_compare(&server, "fee", "headsha", 1).await;
    // A branch is no commit, whatever GitHub says.
    serve_compare(&server, "main", "headsha", 0).await;
    expect_reply(&server, 1, "Fixed in ba5e.").await;
    expect_resolve(&server, "T1", 1).await;

    assert_eq!(
        err(setup.run(&["fixed", PR, "1", "--sha", "01d"]).await),
        "commit 01d comes before c0ffee, on which the finding was raised"
    );
    for sha in ["fee", "main"] {
        assert_eq!(
            err(setup.run(&["fixed", PR, "1", "--sha", sha]).await),
            format!("commit {sha} is not in octo/repo#7")
        );
    }
    assert_eq!(setup.store().load(&PR.parse().unwrap()).unwrap(), vec![]);
    let out = setup.run(&["fixed", PR, "1", "--sha", "ba5e"]).await;
    assert_eq!(out.unwrap(), "FIXED 1 src/lib.rs:4 ba5e\n");

    // A comment on the conversation names no commit to compare with, so the
    // time tells.
    for (sha, date) in [
        ("01d", "2026-12-11T11:00:00Z"),
        ("ba5e", "2026-12-11T13:00:00Z"),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/repos/octo/repo/commits/{sha}")))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "commit": { "committer": { "date": date } } })),
            )
            .mount(&server)
            .await;
    }
    assert_eq!(
        err(setup.run(&["fixed", PR, "3", "--sha", "01d"]).await),
        "commit 01d is older than the finding"
    );
    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/issues/7/comments"))
        .and(body_string_contains("Fixed in ba5e."))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": 98 })))
        .expect(1)
        .mount(&server)
        .await;
    setup
        .run(&["fixed", PR, "3", "--sha", "ba5e"])
        .await
        .unwrap();
}

#[tokio::test]
async fn waits_for_a_pushed_commit() {
    let (server, setup) = start().await;
    setup.configure("fixed.wait_secs = 1\n");
    assert_eq!(
        err(setup.run(&["fixed", PR, "1", "--sha", "f00"]).await),
        "commit f00 is not in octo/repo#7, also not after 1 s; push it first"
    );
    // GitHub lists the commit only on the second read.
    serve_commits(&server, &["0ld", "c0ffee"], Some(1)).await;
    expect_reply(&server, 1, "Fixed in abc.").await;
    expect_resolve(&server, "T1", 1).await;
    setup
        .run(&["fixed", PR, "1", "--sha", "abc"])
        .await
        .unwrap();
    let entries = setup.store().load(&PR.parse().unwrap()).unwrap();
    assert_eq!(entries[0].fixed_sha.as_deref(), Some("abc"));
}

/// Serves the commits `shas` of the pull request before the others, `times`
/// times or always.
async fn serve_commits(server: &MockServer, shas: &[&str], times: Option<u64>) {
    let commits: Vec<Value> = shas.iter().map(|sha| json!({ "sha": sha })).collect();
    let mock = Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7/commits"))
        .respond_with(ResponseTemplate::new(200).set_body_json(commits))
        .with_priority(1);
    match times {
        Some(times) => mock.up_to_n_times(times).mount(server).await,
        None => mock.mount(server).await,
    }
}

/// Serves the pull request with its head `sha` on `branch` of the
/// repository `from`.
async fn serve_pull_from(server: &MockServer, sha: &str, branch: &str, from: &str) {
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "head": { "sha": sha, "ref": branch, "repo": { "full_name": from } },
            "base": { "ref": "main", "repo": { "full_name": "octo/repo" } },
        })))
        .with_priority(1)
        .mount(server)
        .await;
}

/// Serves the pull request with its head `sha` on `branch`.
async fn serve_pull(server: &MockServer, sha: &str, branch: &str) {
    serve_pull_from(server, sha, branch, "octo/repo").await;
}

/// Runs git with `args` in `dir` and returns what it printed.
fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let mut git = std::process::Command::new("git");
    // In a git hook, these name the repository of the hook.
    for var in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_OBJECT_DIRECTORY",
    ] {
        git.env_remove(var);
    }
    let output = git
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// Makes the directory of `setup` a checkout of `branch` of `remote`, with
/// one commit, and returns that commit.
fn checkout(setup: &Setup, remote: &str, branch: &str) -> String {
    let dir = setup.dir.path();
    git(dir, &["init", "-q", "-b", branch]);
    git(dir, &["remote", "add", "origin", remote]);
    git(dir, &["commit", "-q", "--allow-empty", "-m", "Fix"]);
    git(dir, &["rev-parse", "HEAD"])
}

#[tokio::test]
async fn takes_the_local_commit_of_the_branch() {
    let (server, setup) = start().await;
    setup.configure("fixed.wait_secs = 1\n");
    let local = checkout(&setup, "git@github.com:octo/repo.git", "fix");
    // GitHub still names the commit before the push.
    serve_pull(&server, "headsha", "fix").await;
    assert_eq!(
        err(setup.run(&["fixed", PR, "1"]).await),
        format!("commit {local} is not in octo/repo#7, also not after 1 s; push it first")
    );
    serve_commits(&server, &["c0ffee", &local], None).await;
    expect_reply(&server, 1, &format!("Fixed in {local}.")).await;
    expect_resolve(&server, "T1", 1).await;
    setup.run(&["fixed", PR, "1"]).await.unwrap();
    let entries = setup.store().load(&PR.parse().unwrap()).unwrap();
    assert_eq!(entries[0].fixed_sha.as_deref(), Some(local.as_str()));
}

#[tokio::test]
async fn takes_the_local_head_of_the_branch_unchecked() {
    let (server, setup) = start().await;
    let local = checkout(&setup, "https://github.com/octo/repo.git", "fix");
    // A tag of the same name doesn't hide the branch.
    git(setup.dir.path(), &["tag", "fix"]);
    // GitHub lists only the first 250 commits, without the head.
    serve_pull(&server, &local, "fix").await;
    serve_commits(&server, &["c0ffee"], None).await;
    expect_reply(&server, 1, &format!("Fixed in {local}.")).await;
    expect_resolve(&server, "T1", 1).await;
    setup.run(&["fixed", PR, "1"]).await.unwrap();
}

#[tokio::test]
async fn takes_the_head_unless_the_checkout_is_the_branch() {
    for (remote, branch) in [
        ("https://github.com/octo/other.git", "fix"),
        ("https://github.com/octo/repo.git", "other"),
    ] {
        let (server, setup) = start().await;
        checkout(&setup, remote, branch);
        serve_pull(&server, "headsha", "fix").await;
        expect_reply(&server, 1, "Fixed in headsha.").await;
        expect_resolve(&server, "T1", 1).await;
        setup.run(&["fixed", PR, "1"]).await.unwrap();
    }
}

#[tokio::test]
async fn takes_the_head_of_a_fork() {
    let (server, setup) = start().await;
    checkout(&setup, "https://github.com/octo/repo.git", "main");
    serve_pull_from(&server, "headsha", "main", "someone/repo").await;
    expect_reply(&server, 1, "Fixed in headsha.").await;
    expect_resolve(&server, "T1", 1).await;
    setup.run(&["fixed", PR, "1"]).await.unwrap();
}

#[tokio::test]
async fn takes_the_head_in_a_checkout_without_a_commit() {
    let (server, setup) = start().await;
    let dir = setup.dir.path();
    git(dir, &["init", "-q", "-b", "fix"]);
    git(
        dir,
        &["remote", "add", "origin", "https://github.com/octo/repo"],
    );
    serve_pull(&server, "headsha", "fix").await;
    expect_reply(&server, 1, "Fixed in headsha.").await;
    expect_resolve(&server, "T1", 1).await;
    setup.run(&["fixed", PR, "1"]).await.unwrap();
}

#[tokio::test]
async fn refuses_a_fix_before_the_finding() {
    let (_server, setup) = start().await;
    assert_eq!(
        err(setup.run(&["fixed", PR, "1", "--sha", "0ld"]).await),
        "commit 0ld comes before c0ffee, on which the finding was raised"
    );
    assert_eq!(setup.store().load(&PR.parse().unwrap()).unwrap(), vec![]);
}

#[tokio::test]
async fn corrects_the_commit_of_a_fix() {
    let (server, setup) = start().await;
    setup.configure("fixed.wait_secs = 0\n");
    assert_eq!(
        err(setup
            .run(&["fixed", PR, "1", "--sha", "abc", "--amend"])
            .await),
        "finding 1 is not recorded"
    );
    expect_reply(&server, 1, "Fixed in c0ffee.").await;
    expect_resolve(&server, "T1", 2).await;
    setup
        .run(&["fixed", PR, "1", "--sha", "c0ffee"])
        .await
        .unwrap();
    assert_eq!(
        err(setup
            .run(&["fixed", PR, "1", "--sha", "f00", "--amend"])
            .await),
        "commit f00 is not in octo/repo#7"
    );
    expect_reply(&server, 1, "Correction: fixed in abc, not in c0ffee.").await;
    let out = setup
        .run(&["fixed", PR, "1", "--sha", "abc", "--amend"])
        .await
        .unwrap();
    assert_eq!(out, "FIXED 1 src/lib.rs:4 abc\n");
    let entries = setup.store().load(&PR.parse().unwrap()).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].fixed_sha.as_deref(), Some("abc"));
    assert_eq!(
        err(setup.run(&["fixed", PR, "1"]).await),
        "finding 1 is already recorded as fixed"
    );
    assert_eq!(
        err(setup
            .run(&["reject", PR, "1", "--reason", "No.", "--amend"])
            .await),
        "finding 1 is not recorded as rejected"
    );
}

#[tokio::test]
async fn corrects_a_rejection() {
    let (server, setup) = start().await;
    let pr = PR.parse().unwrap();
    let reject = ["reject", PR, "1", "--reason", "Better.", "--amend"];
    assert_eq!(err(setup.run(&reject).await), "finding 1 is not recorded");
    expect_resolve(&server, "T1", 3).await;
    expect_reply(&server, 1, "Wrong.").await;
    setup
        .run(&["reject", PR, "1", "--reason", "Wrong."])
        .await
        .unwrap();
    // As if it had been answered like another finding and by a rule.
    let mut entry = setup.store().load(&pr).unwrap().remove(0);
    entry.same_as = Some("5".into());
    entry.rule = Some("docs".into());
    setup.store().append(&pr, &entry).unwrap();

    expect_reply(&server, 1, "Better.").await;
    let out = setup.run(&reject).await.unwrap();
    assert_eq!(out, "REJECTED 1 src/lib.rs:4 Better.\n");
    let entries = setup.store().load(&pr).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].reason.as_deref(), Some("Better."));
    assert_eq!((&entries[0].same_as, &entries[0].rule), (&None, &None));

    expect_reply(&server, 1, "Fixed in abc.").await;
    let out = setup
        .run(&["fixed", PR, "1", "--sha", "abc", "--amend"])
        .await
        .unwrap();
    assert_eq!(out, "FIXED 1 src/lib.rs:4 abc\n");
    let entries = setup.store().load(&pr).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].kind, Kind::Fixed);
    assert_eq!(entries[0].fixed_sha.as_deref(), Some("abc"));
    assert_eq!(entries[0].reason, None);
}

#[tokio::test]
async fn corrects_a_fix_in_the_head_with_a_note() {
    let (server, setup) = start().await;
    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/issues/7/comments"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": 98 })))
        .expect(2)
        .mount(&server)
        .await;
    setup
        .run(&["fixed", PR, "3", "--sha", "abc", "--note", "Moved."])
        .await
        .unwrap();
    setup.run(&["fixed", PR, "3", "--amend"]).await.unwrap();
    let entries = setup.store().load(&PR.parse().unwrap()).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].fixed_sha.as_deref(), Some("headsha"));
    assert_eq!(entries[0].reason.as_deref(), Some("Moved."));
}

#[tokio::test]
async fn records_without_writing() {
    let (server, setup) = start().await;
    let out = setup.run(&["record", PR, "1", "1"]).await.unwrap();
    assert_eq!(out, "REJECTED 1 src/lib.rs:4 Not a bug.\n");
    // Already recorded: nothing new.
    assert_eq!(setup.run(&["record", PR, "1"]).await.unwrap(), "");
    let out = setup
        .run(&["record", PR, "3", "2", "--reason", "Old."])
        .await
        .unwrap();
    assert_eq!(out, "REJECTED 3 - Old.\nREJECTED 2 README.md Old.\n");
    let writes = server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| {
            // Reads go to GraphQL as queries; every other POST writes.
            r.method.as_str() == "POST"
                && (r.url.path() != "/graphql"
                    || String::from_utf8_lossy(&r.body).contains("mutation"))
        })
        .count();
    assert_eq!(writes, 0);
}

#[tokio::test]
async fn record_needs_a_reason() {
    let (_server, setup) = start().await;
    assert_eq!(
        err(setup.run(&["record", PR, "1", "3"]).await),
        "finding 3 is not in a thread; give --reason"
    );
    // A failed batch records nothing, not even the valid finding before.
    assert_eq!(setup.store().load(&PR.parse().unwrap()).unwrap(), []);
    assert_eq!(
        err(setup.run(&["record", PR, "2", "--reason", " "]).await),
        "thread 2 has no reply of yours; give --reason"
    );
}

#[tokio::test]
async fn records_a_real_thread() {
    let server = MockServer::start().await;
    let pr = "udondan/fritz#241";
    serve_fixture(&server, pr).await;
    Mock::given(method("GET"))
        .and(path("/user"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "login": "user-1" })))
        .expect(1)
        .mount(&server)
        .await;
    let setup = Setup::new(&server.uri());
    let out = setup
        .run(&["record", pr, "4887641166", "4887641176"])
        .await
        .unwrap();
    assert!(out.starts_with(
        "REJECTED 4887641166 crates/fritz-core/src/change/update.rs:116 Not fixing: State"
    ));
    let entries = setup.store().load(&pr.parse().unwrap()).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].bot.as_deref(), Some("sourcery"));
    // The reason is the whole reply of user-1, the second comment.
    let threads = fixture(pr, "threads.json");
    for (entry, thread) in entries.iter().zip(threads.as_array().unwrap()) {
        let reply = &thread["comments"]["nodes"][1];
        assert_eq!(reply["author"]["login"], "user-1");
        assert_eq!(
            entry.reason.as_deref(),
            reply["body"].as_str().map(str::trim)
        );
    }
}

#[tokio::test]
async fn lists_after_answering() {
    let (server, setup) = start().await;
    expect_reply(&server, 1, "No.").await;
    expect_resolve(&server, "T1", 1).await;
    setup
        .run(&["reject", PR, "1", "--reason", "No."])
        .await
        .unwrap();
    assert_eq!(
        setup.run(&["list", PR]).await.unwrap(),
        "REJECTED 1 src/lib.rs:4 No.\n"
    );
}

#[tokio::test]
async fn answers_findings_in_reviews_and_comments_with_several() {
    let server = MockServer::start().await;
    let pr = "folo-rs/folo#1025";
    serve_fixture(&server, pr).await;
    let review = "https://github.com/folo-rs/folo/pull/1025#pullrequestreview-6185347888";
    Mock::given(method("POST"))
        .and(path("/repos/folo-rs/folo/issues/1025/comments"))
        .and(body_partial_json(json!({ "body": format!(
            "{review}\n\n> Retain callbacks during failure cleanup racing with shutdown\n\n\
             Fixed in abc."
        ) })))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": 98 })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/folo-rs/folo/pulls/1025/commits"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{ "sha": "abc" }])))
        .mount(&server)
        .await;
    let setup = Setup::new(&server.uri());
    let out = setup
        .run(&["fixed", pr, "6185347888.2", "--sha", "abc"])
        .await
        .unwrap();
    assert_eq!(
        out,
        "FIXED 6185347888.2 packages/vicinal/src/hooks/registry.rs:251 abc\n"
    );
    assert_eq!(
        err(setup.run(&["record", pr, "6185347888.1"]).await),
        "finding 6185347888.1 is not in a thread; give --reason"
    );
    setup
        .run(&["record", pr, "6185347888.1", "--reason", "Covered."])
        .await
        .unwrap();
    let entries = setup.store().load(&pr.parse().unwrap()).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1].bot.as_deref(), Some("copilot"));
    assert_eq!(entries[1].line, Some(143));
    assert_eq!(
        entries[1].finding,
        "Guard retained hooks against panics on all exit paths\n\n\
         Both scheduler paths drop this bare `Arc` without containment on shutdown rejection or \
         an early `?` exit. If shutdown detaches the registry while an observer factory is \
         running, that can destroy the last hook reference; a panicking capture destructor then \
         poisons the pool and makes submission panic. Return a retained-hook guard whose \
         destructor contains callback destruction on every exit path."
    );
    assert_eq!(
        err(setup
            .run(&["reject", pr, "6185347888.3", "--reason", "No."])
            .await),
        "folo-rs/folo#1025 has no comment or review 6185347888 with a finding 3"
    );
    assert!(
        err(setup
            .run(&["reject", pr, "6185347888.0", "--reason", "No."])
            .await)
        .contains("\"6185347888.0\" is not a finding: use <id> or <id>.<n>")
    );
}

#[tokio::test]
async fn rejects_a_finding_in_a_comment_with_several() {
    let server = MockServer::start().await;
    let pr = "AgentWorkforce/relay#2336";
    serve_fixture(&server, pr).await;
    Mock::given(method("POST"))
        .and(path("/repos/AgentWorkforce/relay/issues/2336/comments"))
        // As JSON, with its line breaks escaped.
        .and(body_string_contains(
            r"https://github.com/AgentWorkforce/relay/pull/2336#issuecomment-7372452852\n\n> Restore temporary-directory cleanup after the old runner settles.\n\nNo.",
        ))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": 98 })))
        .expect(1)
        .mount(&server)
        .await;
    let setup = Setup::new(&server.uri());
    let out = setup
        .run(&["reject", pr, "7372452852.2", "--reason", "No."])
        .await
        .unwrap();
    assert_eq!(
        out,
        "REJECTED 7372452852.2 crates/relay-node/tests/support/outbound_harness.rs:661 No.\n"
    );
    let entries = setup.store().load(&pr.parse().unwrap()).unwrap();
    assert_eq!(entries[0].source, review_loop::store::Source::IssueComment);
    assert_eq!(
        entries[0].finding,
        "**Restore temporary-directory cleanup after the old runner settles.**\n\n\
         If `edit_stopped_state` panics, the old runner has already settled and no replacement \
         has started. But `settle_runner` left cleanup disabled, so the temporary directory \
         remains after the harness unwinds. Restore cleanup for the stopped interval immediately \
         after successful settlement. Keep the directory retained if settlement fails or a \
         replacement still owns it.\n\n\
         Based on learnings, Rust workspace tests should use \u{201c}isolated temporary \
         directories with cleanup,\u{201d} and harness state must not be reused after failed \
         settlement.\n\
         <!-- coderabbit-global-learning v1 gid=3afc8c80709ec324 scope=practice -->"
    );
}
