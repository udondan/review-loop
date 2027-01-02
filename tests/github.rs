//! The GitHub client: requests, pagination and errors.

mod common;

use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::{serve_editors, threads_page};
use review_loop::forge::github::GitHub;
use review_loop::forge::{
    Check, CheckState, Comment, CommitStatus, Forbidden, Forge, Pull, RateLimited,
};
use review_loop::pr_ref::PrRef;
use review_loop::store::Store;
use serde_json::{Value, json};
use wiremock::matchers::{
    body_json, body_partial_json, body_string_contains, header, method, path, query_param,
};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn pr() -> PrRef {
    "octo/repo#7".parse().unwrap()
}

fn thread(n: u64) -> Value {
    json!({
        "id": format!("T{n}"), "isResolved": false, "path": "src/lib.rs",
        "line": null, "originalLine": n,
        "comments": { "nodes": [{
            "databaseId": n, "author": null, "body": "b",
            "url": format!("https://github.com/octo/repo/pull/7#discussion_r{n}"),
            "createdAt": "2026-12-11T12:00:00Z", "originalCommit": null,
        }] },
    })
}

fn comment(n: u64) -> Value {
    json!({
        "id": n, "user": { "login": "octocat" }, "body": null,
        "html_url": format!("https://github.com/octo/repo/pull/7#issuecomment-{n}"),
        "created_at": "2026-12-11T12:00:00Z",
    })
}

/// A read is tried again while GitHub can't answer for the moment, up to
/// the last pause; a write, or any other refusal, is not.
#[tokio::test]
async fn reads_again_after_an_outage() {
    const PAUSES: [Duration; 2] = [Duration::ZERO; 2];
    let (server, github) = setup().await;
    let github = github.retrying(&PAUSES);
    let fails = |verb: &str, at: &str, status: u16| {
        Mock::given(method(verb))
            .and(path(at))
            .respond_with(ResponseTemplate::new(status))
    };
    let query_fails = |query: &str| {
        Mock::given(method("POST"))
            .and(path("/graphql"))
            .and(body_string_contains(query))
            .respond_with(ResponseTemplate::new(503))
    };
    // Two failures, then the answer.
    fails("GET", "/user", 503)
        .up_to_n_times(1)
        .with_priority(1)
        .expect(1)
        .mount(&server)
        .await;
    fails("GET", "/user", 504)
        .up_to_n_times(1)
        .with_priority(2)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/user"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "login": "me", "id": 1 })))
        .expect(1)
        .mount(&server)
        .await;
    github.current_user().await.unwrap();

    fails("GET", "/repos/octo/repo/pulls/7", 502)
        .expect(3)
        .mount(&server)
        .await;
    fails("GET", "/repos/octo/repo/issues/7/comments", 500)
        .expect(3)
        .mount(&server)
        .await;
    fails("GET", "/repos/octo/repo/pulls/7/reviews", 422)
        .expect(1)
        .mount(&server)
        .await;
    fails("POST", "/repos/octo/repo/issues/7/comments", 503)
        .expect(1)
        .mount(&server)
        .await;
    query_fails("resolveReviewThread")
        .expect(1)
        .mount(&server)
        .await;
    query_fails("reviewThreads").expect(3).mount(&server).await;
    assert!(err(github.pull(&pr()).await).contains("502 Bad Gateway"));
    assert!(err(github.issue_comments(&pr()).await).contains("500 Internal"));
    assert!(err(github.reviews(&pr()).await).contains("422 Unprocessable"));
    assert!(err(github.post_comment(&pr(), "hi").await).contains("503 Service"));
    assert!(err(github.resolve_thread("T1").await).contains("503 Service"));
    assert!(err(github.review_threads(&pr()).await).contains("503 Service"));
}

/// A read is tried again while no connection is made, and fails like before
/// if none is made up to the last pause.
#[tokio::test]
async fn reads_again_after_a_connection_error() {
    const PAUSES: [Duration; 100] = [Duration::from_millis(50); 100];
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let github = GitHub::new(&format!("http://127.0.0.1:{port}"), "secret".into()).unwrap();

    let error = err(github.clone().retrying(&PAUSES[..2]).current_user().await);
    assert!(
        error.starts_with("can't reach GitHub to read the current user: "),
        "{error}"
    );

    let late = async {
        tokio::time::sleep(Duration::from_millis(120)).await;
        let listener = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
        let server = MockServer::builder().listener(listener).start().await;
        Mock::given(method("GET"))
            .and(path("/user"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({ "login": "me", "id": 1 })),
            )
            .mount(&server)
            .await;
        server
    };
    let github = github.retrying(&PAUSES);
    let (_server, user) = tokio::join!(late, github.current_user());
    user.unwrap();
}

/// A GitHub that closes the first `closed` connections once it read the
/// request, without an answer, and then answers; with the number of
/// connections made so far.
fn closing_server(closed: usize) -> (String, Arc<AtomicUsize>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let made = Arc::new(AtomicUsize::new(0));
    let count = made.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let _ = stream.read(&mut [0; 4096]).unwrap();
            if count.fetch_add(1, Ordering::SeqCst) >= closed {
                let body = r#"{"login":"me","id":1}"#;
                let length = body.len();
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n{body}"
                )
                .unwrap();
            }
        }
    });
    (url, made)
}

/// A read is tried again when GitHub closes the connection before it
/// answers; a write is not, since it may have happened all the same.
#[tokio::test]
async fn reads_again_after_a_broken_connection() {
    const PAUSES: [Duration; 2] = [Duration::ZERO; 2];
    let (url, made) = closing_server(1);
    let github = GitHub::new(&url, "secret".into()).unwrap();
    assert_eq!(github.retrying(&PAUSES).current_user().await.unwrap(), "me");
    assert_eq!(made.load(Ordering::SeqCst), 2);

    let (url, made) = closing_server(1);
    let github = GitHub::new(&url, "secret".into()).unwrap();
    let error = err(github.retrying(&PAUSES).post_comment(&pr(), "hi").await);
    assert!(
        error.starts_with("can't reach GitHub to comment on"),
        "{error}"
    );
    assert_eq!(made.load(Ordering::SeqCst), 1);
}

fn err<T>(result: anyhow::Result<T>) -> String {
    format!("{:#}", result.err().unwrap())
}

async fn setup() -> (MockServer, GitHub) {
    let server = MockServer::start().await;
    let github = GitHub::new(&server.uri(), "secret".into()).unwrap();
    (server, github)
}

#[tokio::test]
async fn reads_every_page_of_threads() {
    let (server, github) = setup().await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(header("authorization", "Bearer secret"))
        .and(body_partial_json(json!({ "variables": { "after": null } })))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(threads_page(&json!([thread(1)]), Some("c1"))),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_partial_json(json!({ "variables": { "after": "c1" } })))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(threads_page(&json!([thread(2)]), None)),
        )
        .mount(&server)
        .await;
    let threads = github.review_threads(&pr()).await.unwrap();
    assert_eq!(threads.len(), 2);
    assert_eq!(threads[0].id, "T1");
    assert_eq!(threads[1].line, Some(2), "falls back to the original line");
    assert_eq!(threads[1].comments[0].author, None);
}

#[tokio::test]
async fn reads_every_page_of_comments() {
    let (server, github) = setup().await;
    let full: Vec<Value> = (1..=100).map(comment).collect();
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/issues/7/comments"))
        .and(query_param("page", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(full))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/issues/7/comments"))
        .and(query_param("page", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([comment(101)])))
        .mount(&server)
        .await;
    serve_editors(&server, &[], &[]).await;
    let comments = github.issue_comments(&pr()).await.unwrap();
    assert_eq!(comments.len(), 101);
    assert_eq!(comments[100].id, 101);
    assert_eq!(comments[100].body, "");
    assert_eq!(comments[100].author.as_deref(), Some("octocat"));
}

/// The comments after a write are read again, after each pause, while the
/// new one is not among them; after the last pause, they are taken as read.
#[tokio::test]
async fn reads_comments_again_until_the_new_one_shows() {
    const PAUSES: [Duration; 2] = [Duration::ZERO; 2];
    let (server, github) = setup().await;
    let github = github.retrying(&PAUSES);
    let comments = |ids: &[u64]| {
        let page: Vec<Value> = ids.iter().copied().map(comment).collect();
        Mock::given(method("GET"))
            .and(path("/repos/octo/repo/issues/7/comments"))
            .and(query_param("page", "1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(page))
    };
    serve_editors(&server, &[], &[]).await;
    // A copy without the new comment 3, then the current list.
    comments(&[1])
        .up_to_n_times(1)
        .with_priority(1)
        .expect(1)
        .mount(&server)
        .await;
    comments(&[1, 2, 3])
        .with_priority(2)
        .expect(1)
        .mount(&server)
        .await;
    let read = github.issue_comments_with(&pr(), 3).await.unwrap();
    assert_eq!(read.iter().map(|c| c.id).collect::<Vec<_>>(), [1, 2, 3]);
    server.verify().await;

    // A comment that never shows: one read and one after each pause.
    server.reset().await;
    serve_editors(&server, &[], &[]).await;
    comments(&[1]).expect(3).mount(&server).await;
    let read = github.issue_comments_with(&pr(), 3).await.unwrap();
    assert_eq!(read.iter().map(|c| c.id).collect::<Vec<_>>(), [1]);
}

#[tokio::test]
async fn reads_user_and_head() {
    let (server, github) = setup().await;
    Mock::given(method("GET"))
        .and(path("/user"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "login": "me" })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "title": "fix: a bug",
            "head": { "sha": "abc", "ref": "fix", "repo": { "full_name": "octo/repo" } },
            "base": { "ref": "main", "sha": "b0", "repo": { "full_name": "octo/repo" } },
            "user": { "login": "alice" },
            "labels": [{ "name": "bug" }],
            "requested_reviewers": [{ "login": "rev[bot]" }],
            "state": "closed",
            "html_url": "https://github.com/octo/repo/pull/7",
            "merged": true,
            "merge_commit_sha": "def",
            "mergeable": false,
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/commits/abc"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({ "commit": { "committer": { "date": "2026-12-11T12:00:00Z" } } }),
        ))
        .mount(&server)
        .await;
    assert_eq!(github.current_user().await.unwrap(), "me");
    assert_eq!(
        github.pull(&pr()).await.unwrap(),
        Pull {
            title: "fix: a bug".to_owned(),
            head: "abc".to_owned(),
            base: "main".to_owned(),
            base_sha: "b0".to_owned(),
            branch: "fix".to_owned(),
            fork: false,
            author: Some("alice".to_owned()),
            labels: vec!["bug".to_owned()],
            reviewers: vec!["rev[bot]".to_owned()],
            open: false,
            conflict: true,
            url: Some("https://github.com/octo/repo/pull/7".to_owned()),
            merged: Some("def".to_owned()),
        }
    );
    assert_eq!(
        github.commit_time(&pr(), "abc").await.unwrap().to_string(),
        "2026-12-11T12:00:00Z"
    );
}

#[tokio::test]
async fn writes_replies_and_resolves() {
    let (server, github) = setup().await;
    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/pulls/7/comments/5/replies"))
        .and(body_partial_json(json!({ "body": "reply" })))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": 6 })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/issues/7/comments"))
        .and(body_partial_json(json!({ "body": "comment" })))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": 8 })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("resolveReviewThread"))
        .and(body_partial_json(json!({ "variables": { "id": "T1" } })))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({ "data": { "resolveReviewThread": { "thread": { "id": "T1" } } } }),
        ))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/pulls/7/requested_reviewers"))
        .and(body_partial_json(json!({ "reviewers": ["rev[bot]"] })))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "number": 7 })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/issues/7/labels"))
        .and(body_partial_json(json!({ "labels": ["review"] })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{ "name": "review" }])))
        .expect(1)
        .mount(&server)
        .await;
    github.request_reviewer(&pr(), "rev[bot]").await.unwrap();
    github.add_label(&pr(), "review").await.unwrap();
    github.reply_in_thread(&pr(), 5, "reply").await.unwrap();
    github.post_comment(&pr(), "comment").await.unwrap();
    github.resolve_thread("T1").await.unwrap();
}

fn run(n: usize, status: &str, conclusion: Option<&str>) -> Value {
    json!({ "name": format!("run-{n}"), "status": status, "conclusion": conclusion,
            "html_url": format!("https://github.com/octo/repo/runs/{n}") })
}

/// Check runs over two pages and commit statuses, in every state.
#[tokio::test]
async fn reads_the_checks_of_a_commit() {
    let (server, github) = setup().await;
    let base = "/repos/octo/repo/commits/abc/";
    let full: Vec<Value> = (0..100)
        .map(|n| run(n, "completed", Some("success")))
        .collect();
    let rest = json!([
        run(100, "completed", Some("neutral")),
        run(101, "completed", Some("skipped")),
        run(102, "completed", Some("failure")),
        run(103, "completed", None),
        run(104, "in_progress", None),
        { "id": 9, "name": "Review", "status": "completed", "conclusion": "success",
          "html_url": null, "completed_at": "2026-12-11T12:00:00Z", "app": { "slug": "lab" },
          "output": { "title": "Done", "summary": "No issues\nfound" } },
    ]);
    for (page, runs) in [("1", json!(full)), ("2", rest)] {
        Mock::given(method("GET"))
            .and(path(format!("{base}check-runs")))
            .and(query_param("page", page))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "total_count": 106, "check_runs": runs })),
            )
            .mount(&server)
            .await;
    }
    let statuses = json!([
        { "context": "ok", "state": "success", "target_url": null },
        { "context": "wait", "state": "pending", "target_url": "https://ci/2" },
        { "context": "bad", "state": "error", "target_url": null },
    ]);
    Mock::given(method("GET"))
        .and(path(format!("{base}status")))
        .and(query_param("page", "1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "state": "pending", "statuses": statuses })),
        )
        .mount(&server)
        .await;
    let checks = github.checks(&pr(), "abc").await.unwrap();
    assert_eq!(checks.len(), 109);
    // What a completed run of an app says, as a comment of the app.
    assert!(checks[..105].iter().all(|c| c.report.is_none()));
    let at = "2026-12-11T12:00:00Z".parse().unwrap();
    assert_eq!(
        checks[105].report,
        Some(Comment {
            id: 9,
            author: Some("lab[bot]".into()),
            author_id: None,
            edited_by_other: false,
            body: "Review\nDone\nNo issues\nfound".into(),
            url: String::new(),
            created_at: at,
            updated_at: at,
            commit: Some("abc".into()),
        })
    );
    let states: Vec<CheckState> = checks[99..].iter().map(|c| c.state).collect();
    assert_eq!(
        states,
        [
            CheckState::Success,
            CheckState::Success,
            CheckState::Success,
            CheckState::Failure,
            CheckState::Failure,
            CheckState::Pending,
            CheckState::Success,
            CheckState::Success,
            CheckState::Pending,
            CheckState::Failure,
        ]
    );
    assert_eq!(
        checks[106],
        Check {
            name: "ok".into(),
            state: CheckState::Success,
            url: None,
            report: None,
            running: None,
            skipped: false,
            annotations: 0,
        }
    );
    assert_eq!(checks[107].url.as_deref(), Some("https://ci/2"));
    let names: Vec<&str> = states[3..6].iter().map(|s| s.as_str()).collect();
    assert_eq!(names, ["failure", "failure", "pending"]);
    assert_eq!(checks[106].state.as_str(), "success");
}

/// What GitHub answers for `octocat`, as the version `etag`.
fn user(login: &str, etag: &str) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("etag", etag)
        .set_body_json(json!({ "login": login }))
}

#[tokio::test]
async fn asks_only_whether_a_kept_answer_changed() {
    let (server, github) = setup().await;
    let dir = tempfile::TempDir::new().unwrap();
    // Each command is a client of its own: the answers are kept on disk.
    let github = || github.clone().keeping(Store::new(dir.path()));
    let get = || Mock::given(method("GET")).and(path("/user"));
    let first = get().respond_with(user("one", "\"1\"")).expect(1);
    let first = first.mount_as_scoped(&server).await;
    assert_eq!(github().current_user().await.unwrap(), "one");
    drop(first);

    let same = get()
        .and(header("if-none-match", "\"1\""))
        .respond_with(ResponseTemplate::new(304))
        .expect(2)
        .mount_as_scoped(&server)
        .await;
    assert_eq!(github().current_user().await.unwrap(), "one");
    // An answer that did not change was of use: its file counts as new.
    let kept = || {
        let files = std::fs::read_dir(dir.path().join("github")).unwrap();
        let file = files.map(|file| file.unwrap().path()).next().unwrap();
        std::fs::File::options().write(true).open(file).unwrap()
    };
    let old = std::time::SystemTime::UNIX_EPOCH;
    kept().set_modified(old).unwrap();
    assert_eq!(github().current_user().await.unwrap(), "one");
    assert!(kept().metadata().unwrap().modified().unwrap() > old);
    drop(same);

    // A changed answer takes its place.
    let changed = get()
        .and(header("if-none-match", "\"1\""))
        .respond_with(user("two", "\"2\""))
        .mount_as_scoped(&server)
        .await;
    assert_eq!(github().current_user().await.unwrap(), "two");
    drop(changed);
    get()
        .and(header("if-none-match", "\"2\""))
        .respond_with(ResponseTemplate::new(304))
        .mount(&server)
        .await;
    assert_eq!(github().current_user().await.unwrap(), "two");
}

#[tokio::test]
async fn keeps_each_page_and_media_type() {
    let (server, github) = setup().await;
    let dir = tempfile::TempDir::new().unwrap();
    let github = github.keeping(Store::new(dir.path()));
    let list = "/repos/octo/repo/pulls/7/commits";
    let file = "/repos/octo/repo/contents/a.toml";
    let full: Vec<Value> = (0..100).map(|n| json!({ "sha": n.to_string() })).collect();
    let pages = [
        (list, Some("1"), json!(full).to_string(), "\"p1\""),
        (list, Some("2"), r#"[{"sha":"last"}]"#.into(), "\"p2\""),
        (file, None, "a = 1".into(), "\"f\""),
    ];
    for (at, page, body, etag) in pages {
        let get = || {
            let get = Mock::given(method("GET")).and(path(at));
            match page {
                Some(page) => get.and(query_param("page", page)),
                None => get,
            }
        };
        get()
            .and(header("if-none-match", etag))
            .respond_with(ResponseTemplate::new(304))
            .expect(1)
            .mount(&server)
            .await;
        get()
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("etag", etag)
                    .set_body_string(body),
            )
            .expect(1)
            .mount(&server)
            .await;
    }
    for _ in 0..2 {
        let commits = github.commits(&pr()).await.unwrap();
        assert_eq!((commits.len(), commits[100].as_str()), (101, "last"));
        let text = github.file_at(&pr(), "a.toml", "main").await.unwrap();
        assert_eq!(text.as_deref(), Some("a = 1"));
    }
}

#[tokio::test]
async fn reads_in_full_without_a_store() {
    let (server, github) = setup().await;
    Mock::given(method("GET"))
        .and(path("/user"))
        .respond_with(user("one", "\"1\""))
        .expect(4)
        .mount(&server)
        .await;
    // One it can't write to is as good as none.
    let file = tempfile::NamedTempFile::new().unwrap();
    for github in [github.clone(), github.keeping(Store::new(file.path()))] {
        for _ in 0..2 {
            assert_eq!(github.current_user().await.unwrap(), "one");
        }
    }
    for request in server.received_requests().await.unwrap() {
        assert!(!request.headers.contains_key("if-none-match"));
    }
}

/// The rate limit that `answer` to a GET tells of, if it does.
async fn limit_of(answer: ResponseTemplate) -> Result<RateLimited, anyhow::Error> {
    let (server, github) = setup().await;
    Mock::given(method("GET"))
        .respond_with(answer)
        .mount(&server)
        .await;
    github.current_user().await.unwrap_err().downcast()
}

#[tokio::test]
async fn tells_when_a_rate_limit_resets() {
    let refusal = |status: u16, message: &str| {
        ResponseTemplate::new(status).set_body_json(json!({ "message": message }))
    };
    let spent = |answer: ResponseTemplate| answer.insert_header("x-ratelimit-remaining", "0");
    let reset = "x-ratelimit-reset";

    let limit = limit_of(spent(refusal(403, "No more")).insert_header(reset, "1800000000"))
        .await
        .unwrap();
    assert_eq!(
        limit.to_string(),
        "GitHub refused to read the current user: 403 Forbidden: No more; \
         the limit resets at 2027-01-15T08:00:00Z"
    );

    // The wait GitHub asks for, or else a minute: after a limit that only
    // the message or the status names, or without a time.
    let exceeded = "API rate limit exceeded for user ID 1";
    let cases = [
        (
            refusal(403, "Slow down").insert_header("retry-after", "7"),
            7,
        ),
        (
            refusal(429, "Slow down").insert_header("retry-after", "7"),
            7,
        ),
        (
            spent(refusal(403, "No more")).insert_header("retry-after", "7"),
            7,
        ),
        (
            refusal(403, exceeded)
                .insert_header("x-ratelimit-remaining", "1200")
                .insert_header(reset, "1800000000"),
            60,
        ),
        (refusal(403, "Secondary Rate Limit"), 60),
        (refusal(429, "Slow down"), 60),
        (spent(refusal(403, "No more")), 60),
        (
            refusal(403, "Slow down").insert_header("retry-after", "soon"),
            60,
        ),
        (
            refusal(403, "Slow down").insert_header("retry-after", "9223372036854775807"),
            60,
        ),
    ];
    for (answer, seconds) in cases {
        let before = jiff::Timestamp::now().as_second();
        let limit = limit_of(answer).await.unwrap();
        let wait = limit.until.as_second() - before;
        assert!((seconds..seconds + 10).contains(&wait), "{limit}: {wait}");
    }

    // The token may not: no limit.
    let err = limit_of(refusal(403, "Resource not accessible"))
        .await
        .unwrap_err();
    assert!(err.is::<Forbidden>(), "{err}");
    let err = limit_of(spent(refusal(404, "Not Found"))).await;
    assert!(!err.unwrap_err().is::<Forbidden>());
}

#[tokio::test]
async fn tells_a_rate_limit_of_graphql() {
    let errors = [
        json!({ "type": "RATE_LIMITED", "message": "No more" }),
        json!({ "message": "You have exceeded a secondary rate limit" }),
    ];
    for error in errors {
        let (server, github) = setup().await;
        let answer = ResponseTemplate::new(200)
            .insert_header("x-ratelimit-remaining", "0")
            .insert_header("x-ratelimit-reset", "1800000000")
            .set_body_json(json!({ "errors": [error] }));
        Mock::given(method("POST"))
            .respond_with(answer)
            .mount(&server)
            .await;
        let err = github.review_threads(&pr()).await.unwrap_err();
        let limit = err.downcast_ref::<RateLimited>().unwrap();
        assert_eq!(limit.until.as_second(), 1_800_000_000);
    }
}

#[tokio::test]
async fn reports_errors() {
    let (server, github) = setup().await;
    Mock::given(method("GET"))
        .and(path("/user"))
        .respond_with(
            ResponseTemplate::new(401).set_body_json(json!({ "message": "Bad credentials" })),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7"))
        .respond_with(ResponseTemplate::new(502).set_body_string("<html>"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/issues/7/comments"))
        .respond_with(ResponseTemplate::new(200).set_body_string("not json"))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("resolveReviewThread"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({ "data": null, "errors": [{ "message": "Could not resolve to a node" }] }),
        ))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("reviewThreads"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "data": { "repository": null } })),
        )
        .mount(&server)
        .await;
    assert_eq!(
        err(github.current_user().await),
        "GitHub refused to read the current user: 401 Unauthorized: Bad credentials"
    );
    assert_eq!(
        err(github.pull(&pr()).await),
        "GitHub refused to read octo/repo#7: 502 Bad Gateway: no message"
    );
    assert!(
        err(github.issue_comments(&pr()).await)
            .starts_with("unexpected answer from GitHub to read the comments of octo/repo#7")
    );
    assert_eq!(
        err(github.resolve_thread("T1").await),
        "GitHub refused to resolve thread T1: Could not resolve to a node"
    );
    assert_eq!(
        err(github.review_threads(&pr()).await),
        "octo/repo#7 not found"
    );
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7/reviews"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("query Editors"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "data": { "repository": null } })),
        )
        .mount(&server)
        .await;
    assert_eq!(err(github.reviews(&pr()).await), "octo/repo#7 not found");
}

/// What a query selects to learn who changed a comment last: GitHub only
/// answers what is asked for.
const EDITOR: &str = "editor { ...actor }";

/// A page of comments or reviews (`connection`) with their authors and
/// editors.
fn edited_page(connection: &str, nodes: &Value, next: Option<&str>) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({ "data": { "repository": {
        "pullRequest": { connection: {
            "pageInfo": { "hasNextPage": next.is_some(), "endCursor": next },
            "nodes": nodes,
        } }
    } } }))
}

#[tokio::test]
async fn reads_who_changed_comments_and_reviews_last() {
    let (server, github) = setup().await;
    let bot = json!({ "login": "a-bot", "databaseId": 1 });
    let other = json!({ "login": "a-bot", "databaseId": 2 });
    let first = json!([
        // Changed by another account with the same login.
        { "databaseId": 1, "author": bot, "editor": other },
        // Changed by its author.
        { "databaseId": 2, "author": bot, "editor": { "login": "renamed", "databaseId": 1 } },
        // Of a deleted account.
        { "databaseId": 3, "author": null, "editor": bot },
        { "databaseId": 4, "author": bot, "editor": null },
        // Without IDs, the login decides.
        { "databaseId": 5, "author": { "login": "x[bot]" }, "editor": { "login": "X" } },
        { "databaseId": 6, "author": { "login": "x[bot]" }, "editor": { "login": "y" } },
        // Without an ID, it can't be named.
        { "databaseId": null, "author": bot, "editor": other },
    ]);
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains(EDITOR))
        .and(body_string_contains("query Editors"))
        .and(body_string_contains("comments(first"))
        .and(body_partial_json(json!({ "variables": { "after": null } })))
        .respond_with(edited_page("comments", &first, Some("c1")))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains(EDITOR))
        .and(body_string_contains("comments(first"))
        .and(body_partial_json(json!({ "variables": { "after": "c1" } })))
        .respond_with(edited_page(
            "comments",
            &json!([{ "databaseId": 7, "author": bot, "editor": other }]),
            None,
        ))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains(EDITOR))
        .and(body_string_contains("reviews(first"))
        .respond_with(edited_page(
            "reviews",
            &json!([{ "databaseId": 8, "author": bot, "editor": other }]),
            None,
        ))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/issues/7/comments"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json((1..=7).map(comment).collect::<Vec<_>>()),
        )
        .mount(&server)
        .await;
    let review = |id: u64| {
        json!({
            "id": id, "user": { "login": "a-bot[bot]" }, "body": "b", "state": "COMMENTED",
            "html_url": format!("https://github.com/octo/repo/pull/7#pullrequestreview-{id}"),
            "submitted_at": "2026-12-11T12:00:00Z", "commit_id": "abc",
        })
    };
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7/reviews"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([review(8), review(9)])))
        .mount(&server)
        .await;
    let edited = |comments: Vec<Comment>| {
        comments
            .into_iter()
            .filter(|c| c.edited_by_other)
            .map(|c| c.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        edited(github.issue_comments(&pr()).await.unwrap()),
        [1, 3, 6, 7]
    );
    assert_eq!(edited(github.reviews(&pr()).await.unwrap()), [8]);
}

#[tokio::test]
async fn reads_the_authors_and_editors_of_thread_comments() {
    let (server, github) = setup().await;
    let mut edited = thread(1);
    edited["comments"]["nodes"][0]["author"] = json!({ "login": "a-bot", "databaseId": 1 });
    edited["comments"]["nodes"][0]["editor"] = json!({ "login": "someone", "databaseId": 2 });
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains(EDITOR))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(threads_page(&json!([edited]), None)),
        )
        .mount(&server)
        .await;
    let threads = github.review_threads(&pr()).await.unwrap();
    let comment = &threads[0].comments[0];
    assert!(comment.edited_by_other);
    // Only github.com tells IDs that the adapters know.
    assert_eq!(comment.author_id, None);
}

#[tokio::test]
async fn reports_missing_data_and_unreachable_hosts() {
    let (server, github) = setup().await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&server)
        .await;
    let err = github.resolve_thread("T1").await.unwrap_err();
    assert_eq!(
        err.to_string(),
        "unexpected answer from GitHub to resolve thread T1"
    );

    let (server, github) = setup().await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .respond_with(ResponseTemplate::new(200).set_body_string("{"))
        .mount(&server)
        .await;
    let err = github.resolve_thread("T1").await.unwrap_err();
    assert_eq!(
        err.to_string(),
        "unexpected answer from GitHub to resolve thread T1"
    );

    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/issues/7/comments"))
        .respond_with(ResponseTemplate::new(201).set_body_string("{"))
        .mount(&server)
        .await;
    let err = github.post_comment(&pr(), "hi").await.unwrap_err();
    assert!(
        err.to_string()
            .starts_with("unexpected answer from GitHub to "),
        "{err}"
    );

    // Nothing listens on port 9 of the local host.
    let offline = GitHub::new("http://127.0.0.1:9", "t".into()).unwrap();
    let err = offline.current_user().await.unwrap_err();
    assert_eq!(
        err.to_string(),
        "can't reach GitHub to read the current user"
    );
}

/// A file of a branch, read raw; a missing one is `None`.
#[tokio::test]
async fn reads_a_file_of_a_branch() {
    let (server, github) = setup().await;
    let file = "/repos/octo/repo/contents/.github/review-loop.toml";
    Mock::given(method("GET"))
        .and(path(file))
        .and(query_param("ref", "main"))
        .and(header("accept", "application/vnd.github.raw+json"))
        .respond_with(ResponseTemplate::new(200).set_body_string("bots = {}\n"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(file))
        .and(query_param("ref", "big"))
        .respond_with(ResponseTemplate::new(200).set_body_string("#".repeat((1 << 20) + 1)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(file))
        .and(query_param("ref", "broken"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let target = pr();
    let read = |git_ref: &'static str| github.file_at(&target, ".github/review-loop.toml", git_ref);
    assert_eq!(read("main").await.unwrap().as_deref(), Some("bots = {}\n"));
    assert_eq!(read("gone").await.unwrap(), None);
    let err = read("big").await.unwrap_err();
    assert_eq!(
        err.to_string(),
        ".github/review-loop.toml of big is larger than 1 MiB"
    );
    let err = read("broken").await.unwrap_err();
    assert!(
        err.to_string()
            .starts_with("GitHub refused to read .github/review-loop.toml of broken"),
        "{err:#}"
    );
    let bad = GitHub::new("not a url", "t".to_owned()).unwrap();
    let err = bad.file_at(&pr(), "f", "main").await.unwrap_err();
    assert_eq!(err.to_string(), "invalid API URL not a url");
}

/// Whether someone may write: a missing collaborator may not.
#[tokio::test]
async fn reads_permissions() {
    let (server, github) = setup().await;
    for (login, permission) in [("admin", "admin"), ("writer", "write"), ("reader", "read")] {
        Mock::given(method("GET"))
            .and(path(format!(
                "/repos/octo/repo/collaborators/{login}/permission"
            )))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({ "permission": permission })),
            )
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/collaborators/odd/permission"))
        .respond_with(ResponseTemplate::new(200).set_body_string("not json"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/collaborators/broken/permission"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    assert!(github.may_write(&pr(), "admin").await.unwrap());
    assert!(github.may_write(&pr(), "writer").await.unwrap());
    assert!(!github.may_write(&pr(), "reader").await.unwrap());
    assert!(!github.may_write(&pr(), "stranger").await.unwrap());
    let err = github.may_write(&pr(), "odd").await.unwrap_err();
    assert_eq!(
        err.to_string(),
        "unexpected answer from GitHub to read the permission of odd"
    );
    let err = github.may_write(&pr(), "broken").await.unwrap_err();
    assert!(
        err.to_string()
            .starts_with("GitHub refused to read the permission of broken"),
        "{err:#}"
    );
}

/// A commit status is written with its context, state and description.
#[tokio::test]
async fn writes_a_status() {
    let (server, github) = setup().await;
    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/statuses/abc"))
        .and(body_json(json!({ "state": "failure", "context": "gate",
                               "description": "no", "target_url": "https://x" })))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({})))
        .expect(1)
        .mount(&server)
        .await;
    let status = CommitStatus {
        context: "gate".to_owned(),
        state: CheckState::Failure,
        description: "no".to_owned(),
        target_url: Some("https://x".to_owned()),
    };
    github.set_status(&pr(), "abc", &status).await.unwrap();
}
