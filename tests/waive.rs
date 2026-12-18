//! `waive` against a fake GitHub.

mod common;

use common::Setup;
use serde_json::{Value, json};
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const PR: &str = "octo/repo#7";

#[tokio::test]
async fn adds_and_removes_the_off_label() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/issues/7/labels"))
        .and(body_json(json!({ "labels": ["rlp:claude:off"] })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .expect(3)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/issues/7/labels"))
        .and(body_json(json!({ "labels": ["rlp:codex:off"] })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/repos/octo/repo/issues/7/labels/rlp:claude:off"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .expect(1)
        .mount(&server)
        .await;
    // Waiving a bot removes the label that switches it on.
    Mock::given(method("DELETE"))
        .and(path("/repos/octo/repo/issues/7/labels/rlp:claude:on"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .expect(2)
        .mount(&server)
        .await;
    // A label the pull request does not have.
    Mock::given(method("DELETE"))
        .and(path("/repos/octo/repo/issues/7/labels/rlp:codex:off"))
        .respond_with(ResponseTemplate::new(404))
        .expect(1)
        .mount(&server)
        .await;
    let setup = Setup::new(&server.uri());

    let out = setup.run(&["waive", PR, "claude,codex"]).await.unwrap();
    assert_eq!(
        out,
        "WAIVED claude rlp:claude:off\nWAIVED codex rlp:codex:off\n"
    );
    let out = setup
        .run(&["waive", PR, "claude", "codex", "--drop"])
        .await
        .unwrap();
    assert_eq!(
        out,
        "UNWAIVED claude rlp:claude:off\nUNWAIVED codex rlp:codex:off\n"
    );
    let out = setup.run(&["--json", "waive", PR, "claude"]).await.unwrap();
    let waived: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        waived,
        json!({ "bot": "claude", "label": "rlp:claude:off", "waived": true })
    );
    // Without a label that switches bots on, there is none to remove.
    setup.configure("ready.on_label = \"\"\n");
    setup.run(&["waive", PR, "claude"]).await.unwrap();
}

#[tokio::test]
async fn refuses_what_it_can_not_waive() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;
    let setup = Setup::new(&server.uri());

    let err = setup.run(&["waive", PR, "nobody"]).await.unwrap_err();
    assert_eq!(err.to_string(), "unknown bot nobody");
    let err = setup
        .run(&["waive", PR, "claude", "--drop"])
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("remove the label rlp:claude:off"),
        "{err}"
    );

    setup.configure("ready.off_label = \"\"\n");
    let err = setup.run(&["waive", PR, "claude"]).await.unwrap_err();
    assert_eq!(
        err.to_string(),
        "no bot can be waived: ready.off_label is empty"
    );
}
