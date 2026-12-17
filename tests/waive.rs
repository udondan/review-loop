//! `waive` against a fake GitHub.

mod common;

use common::Setup;
use serde_json::{Value, json};
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const PR: &str = "octo/repo#7";

#[tokio::test]
async fn adds_and_removes_the_waive_label() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/issues/7/labels"))
        .and(body_json(json!({ "labels": ["rlp-waive:claude"] })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/issues/7/labels"))
        .and(body_json(json!({ "labels": ["rlp-waive:codex"] })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/repos/octo/repo/issues/7/labels/rlp-waive:claude"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .expect(1)
        .mount(&server)
        .await;
    // A label the pull request does not have.
    Mock::given(method("DELETE"))
        .and(path("/repos/octo/repo/issues/7/labels/rlp-waive:codex"))
        .respond_with(ResponseTemplate::new(404))
        .expect(1)
        .mount(&server)
        .await;
    let setup = Setup::new(&server.uri());

    let out = setup.run(&["waive", PR, "claude,codex"]).await.unwrap();
    assert_eq!(
        out,
        "WAIVED claude rlp-waive:claude\nWAIVED codex rlp-waive:codex\n"
    );
    let out = setup
        .run(&["waive", PR, "claude", "codex", "--drop"])
        .await
        .unwrap();
    assert_eq!(
        out,
        "UNWAIVED claude rlp-waive:claude\nUNWAIVED codex rlp-waive:codex\n"
    );
    let out = setup.run(&["--json", "waive", PR, "claude"]).await.unwrap();
    let waived: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        waived,
        json!({ "bot": "claude", "label": "rlp-waive:claude", "waived": true })
    );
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
        err.to_string()
            .contains("remove the label rlp-waive:claude"),
        "{err}"
    );

    setup.configure("ready.waive_label = \"\"\n");
    let err = setup.run(&["waive", PR, "claude"]).await.unwrap_err();
    assert_eq!(
        err.to_string(),
        "no bot can be waived: ready.waive_label is empty"
    );
}
