//! The events of a pull request, through GitHub's event subscriptions: a
//! preview, on github.com only, for the accounts it is enabled for.
//!
//! A subscription names the pull request and the types of events; its
//! stream sends each event as it happens, as server-sent events. An event
//! only wakes `watch` up: what changed is read by the next poll.

use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use reqwest::header::CONTENT_TYPE;
use reqwest::{Method, Response, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Notify;

use super::GitHub;
use super::answer::{header, limited_until, names_limit};
use crate::forge::Listener;
use crate::pr_ref::PrRef;
use stream::{End, read};

mod gh;
mod stream;

/// The events that wake `watch` up.
pub(super) const EVENT_TYPES: [&str; 5] = [
    "com.github.pull_request.check_suite.status.changed.v1",
    "com.github.pull_request.review.submitted.v1",
    "com.github.pull_request.head.changed.v1",
    "com.github.pull_request.state.changed.v1",
    "com.github.pull_request.merge_conflict.v1",
];

/// The media type of the stream.
const EVENT_STREAM: &str = "text/event-stream";

/// The first wait before a further try, doubled after each one; shorter in
/// tests.
const MIN_DELAY: Duration = Duration::from_millis(if cfg!(test) { 1 } else { 1000 });
const MAX_DELAY: Duration = Duration::from_millis(if cfg!(test) { 8 } else { 30_000 });

/// How long a stream may stay open; a subscription lasts 24 hours.
const STREAM_TIMEOUT: Duration = Duration::from_hours(24);

/// Why GitHub did not do what was asked.
#[derive(Debug, PartialEq, Eq)]
enum Failure {
    /// For good, for this reason.
    Final(String),
    /// For the moment: try again, not before this long.
    Again(Duration),
    /// There is no such subscription, or no such pull request.
    Gone,
    /// The account has no event subscriptions.
    NotEnabled,
}

/// Why there are no events when the account has no event subscriptions.
const NOT_ENABLED: &str = "GitHub's event subscriptions are not enabled for this account";

/// Whether the REST API at `api_url` has event subscriptions: github.com
/// has them, GitHub Enterprise Server and GHE.com don't. A local address
/// stands in for github.com in tests.
fn supported(api_url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(api_url) else {
        return false;
    };
    matches!(
        url.host_str(),
        Some("api.github.com" | "127.0.0.1" | "localhost" | "[::1]")
    )
}

/// Waits `delay`, or `after` if that is longer; the next delay.
async fn backoff(delay: Duration, after: Duration) -> Duration {
    tokio::time::sleep(delay.max(after)).await;
    (delay * 2).min(MAX_DELAY)
}

/// How long to wait out a rate limit when GitHub does not say.
const LIMIT_WAIT: Duration = Duration::from_secs(60);

/// Why GitHub refused, from its answer.
async fn failure(response: Response) -> Failure {
    let status = response.status();
    let headers = response.headers();
    let until = limited_until(headers).map(|until| {
        let seconds = until.as_second() - Timestamp::now().as_second();
        Duration::from_secs(seconds.try_into().unwrap_or_default())
    });
    // A secondary rate limit may leave the primary one, and name itself in
    // the message only.
    let spent = headers.contains_key("retry-after")
        || header(headers, "x-ratelimit-remaining") == Some("0");
    if status.is_server_error() {
        return Failure::Again(until.unwrap_or_default());
    }
    if status == StatusCode::TOO_MANY_REQUESTS {
        return Failure::Again(until.unwrap_or(LIMIT_WAIT));
    }
    if status == StatusCode::NOT_FOUND {
        return Failure::Gone;
    }
    let body: Value = response.json().await.unwrap_or_default();
    let message = body["message"].as_str().unwrap_or("no message");
    if status == StatusCode::FORBIDDEN && (spent || names_limit(message)) {
        return Failure::Again(until.unwrap_or(LIMIT_WAIT));
    }
    let not_enabled = body["errors"].as_array().is_some_and(|errors| {
        errors
            .iter()
            .any(|e| e["resource"] == "EventSubscription" && e["code"] == "not_enabled")
    }) || message
        .to_ascii_lowercase()
        .contains("event subscriptions are not enabled for this account");
    if not_enabled {
        return Failure::NotEnabled;
    }
    Failure::Final(format!(
        "GitHub refused the event subscription: {status}: {message}"
    ))
}

/// Starts to listen for the events of the pull request `pr`.
pub(super) fn listen(github: &GitHub, pr: &PrRef) -> Listener {
    if !supported(&github.api_url) {
        return Listener::unavailable("GitHub's event subscriptions are only on github.com");
    }
    let github = github.clone();
    let resource = format!(
        "https://github.com/{}/{}/pull/{}",
        pr.owner(),
        pr.repo(),
        pr.number()
    );
    Listener::spawn(move |wake| async move { github.events(&resource, &wake).await })
}

impl GitHub {
    /// Subscribes to the events of the pull request at `resource`; the ID
    /// of the subscription. One that already exists is reused.
    async fn subscribe(&self, resource: &str) -> Result<String, Failure> {
        #[derive(Deserialize)]
        struct Subscription {
            id: String,
        }
        let url = format!("{}/event-subscriptions", self.api_url);
        let body = json!({ "resource_url": resource, "event_types": EVENT_TYPES });
        let Ok(response) = self.request(Method::POST, &url).json(&body).send().await else {
            return Err(Failure::Again(Duration::ZERO));
        };
        if !response.status().is_success() {
            return Err(failure(response).await);
        }
        match response.json::<Subscription>().await {
            Ok(subscription) => Ok(subscription.id),
            Err(err) => Err(Failure::Final(format!(
                "unexpected answer from GitHub to the event subscription: {err}"
            ))),
        }
    }

    /// The stream of the subscription `id`.
    async fn attach(&self, id: &str) -> Result<Response, Failure> {
        let url = format!("{}/event-subscriptions/{id}/events", self.api_url);
        let request = self
            .request_as(Method::GET, &url, EVENT_STREAM)
            .timeout(STREAM_TIMEOUT);
        let Ok(response) = request.send().await else {
            return Err(Failure::Again(Duration::ZERO));
        };
        if !response.status().is_success() {
            return Err(failure(response).await);
        }
        let kind = header(response.headers(), CONTENT_TYPE.as_str()).unwrap_or_default();
        if !kind.starts_with(EVENT_STREAM) {
            return Err(Failure::Final(format!(
                "GitHub sent no event stream, but {kind:?}"
            )));
        }
        Ok(response)
    }

    /// Listens through the events command where the account has no event
    /// subscriptions; why that stopped.
    async fn instead(&self, resource: &str, wake: &Notify) -> String {
        if self.events_command.is_empty() {
            return NOT_ENABLED.to_owned();
        }
        let why = gh::follow(&self.events_command, resource, &self.token, wake).await;
        format!("{NOT_ENABLED}, and {why}")
    }

    /// Wakes `wake` up at each event of the pull request at `resource`,
    /// and after each attach of the stream, as changes made while it was
    /// not attached are not sent. Returns why it stopped for good.
    async fn events(&self, resource: &str, wake: &Arc<Notify>) -> String {
        let mut delay = MIN_DELAY;
        let mut subscription: Option<String> = None;
        loop {
            let id = match subscription.clone() {
                Some(id) => id,
                None => match self.subscribe(resource).await {
                    Ok(id) => subscription.insert(id).clone(),
                    Err(Failure::Again(after)) => {
                        delay = backoff(delay, after).await;
                        continue;
                    }
                    Err(Failure::Gone) => {
                        return "GitHub has no events of the pull request".to_owned();
                    }
                    Err(Failure::NotEnabled) => return self.instead(resource, wake).await,
                    Err(Failure::Final(reason)) => return reason,
                },
            };
            let response = match self.attach(&id).await {
                Ok(response) => response,
                // It may have expired while the stream was not attached.
                Err(Failure::Gone) => {
                    subscription = None;
                    delay = backoff(delay, Duration::ZERO).await;
                    continue;
                }
                Err(Failure::Again(after)) => {
                    delay = backoff(delay, after).await;
                    continue;
                }
                Err(Failure::NotEnabled) => return self.instead(resource, wake).await,
                Err(Failure::Final(reason)) => return reason,
            };
            wake.notify_one();
            let (end, delivered) = read(response, wake).await;
            if end == End::Resubscribe {
                subscription = None;
            }
            // A stream that is closed right away is not attached again
            // every second.
            if delivered {
                delay = MIN_DELAY;
            }
            delay = backoff(delay, Duration::ZERO).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use wiremock::matchers::{body_partial_json, method, path};
    use wiremock::{Mock, MockServer, Respond, ResponseTemplate};

    use super::stream::END_FRAME;
    use super::*;

    #[test]
    fn only_github_com_has_events() {
        assert!(supported("https://api.github.com"));
        assert!(supported("http://127.0.0.1:1234"));
        assert!(!supported("https://github.example.com/api/v3"));
        assert!(!supported("https://api.octo.ghe.com"));
        assert!(!supported("not a url"));
    }

    async fn failure_of(response: ResponseTemplate) -> Failure {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(response)
            .mount(&server)
            .await;
        failure(reqwest::get(server.uri()).await.unwrap()).await
    }

    #[tokio::test]
    async fn tells_why_github_refused() {
        let again = failure_of(ResponseTemplate::new(503).insert_header("retry-after", "5")).await;
        assert_eq!(again, Failure::Again(Duration::from_secs(5)));
        assert_eq!(
            failure_of(ResponseTemplate::new(429)).await,
            Failure::Again(LIMIT_WAIT)
        );
        assert_eq!(failure_of(ResponseTemplate::new(404)).await, Failure::Gone);
        let limited = ResponseTemplate::new(403).insert_header("x-ratelimit-remaining", "0");
        assert_eq!(failure_of(limited).await, Failure::Again(LIMIT_WAIT));
        let secondary = ResponseTemplate::new(403).insert_header("retry-after", "3");
        assert_eq!(
            failure_of(secondary).await,
            Failure::Again(Duration::from_secs(3))
        );
        let named = json!({ "message": "You have exceeded a secondary rate limit" });
        assert_eq!(
            failure_of(ResponseTemplate::new(403).set_body_json(named)).await,
            Failure::Again(LIMIT_WAIT)
        );
        let item = json!({ "message": "Forbidden",
            "errors": [{ "resource": "EventSubscription", "code": "not_enabled" }] });
        let message = json!({ "message": "Event subscriptions are not enabled for this account" });
        for body in [item, message] {
            assert_eq!(
                failure_of(ResponseTemplate::new(403).set_body_json(body)).await,
                Failure::NotEnabled
            );
        }
        let limit = json!({ "message": "Validation Failed" });
        assert_eq!(
            failure_of(ResponseTemplate::new(422).set_body_json(limit)).await,
            Failure::Final(
                "GitHub refused the event subscription: 422 Unprocessable Entity: Validation Failed"
                    .to_owned()
            )
        );
        assert_eq!(
            failure_of(ResponseTemplate::new(400)).await,
            Failure::Final(
                "GitHub refused the event subscription: 400 Bad Request: no message".to_owned()
            )
        );
    }

    fn pr() -> PrRef {
        "octo/repo#7".parse().unwrap()
    }

    fn stream(body: &str) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_raw(body.to_owned(), "text/event-stream; charset=utf-8")
    }

    fn end(reason: &str) -> String {
        format!(
            "event: {END_FRAME}\ndata: {{\"outcome\":\"subscription_ended\",\"reason\":\"{reason}\"}}\n\n"
        )
    }

    /// Answers with each of the responses in turn, and the last one after.
    struct InTurn(std::sync::Mutex<Vec<ResponseTemplate>>);

    impl Respond for InTurn {
        fn respond(&self, _: &wiremock::Request) -> ResponseTemplate {
            let mut answers = self.0.lock().unwrap();
            if answers.len() > 1 {
                answers.remove(0)
            } else {
                answers[0].clone()
            }
        }
    }

    async fn serve_subscription(server: &MockServer, answers: Vec<ResponseTemplate>) {
        let resource = "https://github.com/octo/repo/pull/7";
        Mock::given(method("POST"))
            .and(path("/event-subscriptions"))
            .and(body_partial_json(json!({ "resource_url": resource })))
            .respond_with(InTurn(std::sync::Mutex::new(answers)))
            .mount(server)
            .await;
    }

    async fn serve_stream(server: &MockServer, answers: Vec<ResponseTemplate>) {
        Mock::given(method("GET"))
            .and(path("/event-subscriptions/s1/events"))
            .respond_with(InTurn(std::sync::Mutex::new(answers)))
            .mount(server)
            .await;
    }

    fn created() -> ResponseTemplate {
        ResponseTemplate::new(201).set_body_json(json!({ "id": "s1" }))
    }

    async fn stops(server: &MockServer) -> String {
        stops_with(server, Vec::new()).await
    }

    async fn stops_with(server: &MockServer, command: Vec<String>) -> String {
        let github = GitHub::new(&server.uri(), "t".to_owned())
            .unwrap()
            .listening_through(command);
        let listener = listen(&github, &pr());
        loop {
            if let Some(reason) = listener.stopped() {
                return reason;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn wakes_at_each_event_and_attaches_again() {
        let server = MockServer::start().await;
        serve_subscription(&server, vec![created()]).await;
        let reconnect =
            format!("event: {END_FRAME}\ndata: {{\"outcome\":\"reconnect\",\"reason\":\"x\"}}\n\n");
        serve_stream(
            &server,
            vec![
                ResponseTemplate::new(502),
                stream(&format!(": hi\n\ndata: {{}}\n\n{reconnect}")),
                stream(""),
                stream(&end("expired")),
                ResponseTemplate::new(404),
                stream(&end("deleted")),
                ResponseTemplate::new(403),
            ],
        )
        .await;
        assert_eq!(
            stops(&server).await,
            "GitHub refused the event subscription: 403 Forbidden: no message"
        );
        let requests = server.received_requests().await.unwrap();
        let subscribed = requests.iter().filter(|r| r.method == Method::POST).count();
        // At the start, after it expired, after it was gone and after it
        // was deleted.
        assert_eq!(subscribed, 4);
    }

    #[tokio::test]
    async fn subscribes_again_while_github_cannot_answer() {
        let server = MockServer::start().await;
        let odd = ResponseTemplate::new(200).set_body_string("odd");
        serve_subscription(&server, vec![ResponseTemplate::new(500), created()]).await;
        serve_stream(&server, vec![odd]).await;
        assert_eq!(
            stops(&server).await,
            "GitHub sent no event stream, but \"text/plain\""
        );
    }

    #[tokio::test]
    async fn stops_where_the_subscription_cannot_be() {
        let server = MockServer::start().await;
        serve_subscription(&server, vec![ResponseTemplate::new(404)]).await;
        assert_eq!(
            stops(&server).await,
            "GitHub has no events of the pull request"
        );
        let server = MockServer::start().await;
        serve_subscription(&server, vec![ResponseTemplate::new(422)]).await;
        assert!(stops(&server).await.contains("422"));
        let server = MockServer::start().await;
        let bad = ResponseTemplate::new(201).set_body_string("{}");
        serve_subscription(&server, vec![bad]).await;
        assert!(stops(&server).await.starts_with("unexpected answer"));
        let server = MockServer::start().await;
        serve_subscription(&server, vec![created()]).await;
        serve_stream(&server, vec![ResponseTemplate::new(403)]).await;
        assert!(stops(&server).await.contains("403"));
    }

    #[tokio::test]
    async fn listens_through_the_command_where_the_account_has_no_subscriptions() {
        let refused = || {
            let body = json!({ "message": "Event subscriptions are not enabled for this account" });
            ResponseTemplate::new(403).set_body_json(body)
        };
        let server = MockServer::start().await;
        serve_subscription(&server, vec![refused()]).await;
        assert_eq!(stops(&server).await, NOT_ENABLED);
        let command = vec![
            "sh".to_owned(),
            "-c".to_owned(),
            "echo gone >&2; exit 1".to_owned(),
        ];
        assert_eq!(
            stops_with(&server, command.clone()).await,
            format!("{NOT_ENABLED}, and sh ended: gone")
        );
        let server = MockServer::start().await;
        serve_subscription(&server, vec![created()]).await;
        serve_stream(&server, vec![refused()]).await;
        assert_eq!(
            stops_with(&server, command).await,
            format!("{NOT_ENABLED}, and sh ended: gone")
        );
    }

    #[tokio::test]
    async fn tries_again_where_github_cannot_be_reached() {
        // Nothing listens at a port that was let go of.
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let uri = format!("http://127.0.0.1:{port}");
        let github = GitHub::new(&uri, "t".to_owned()).unwrap();
        let wake = Arc::new(Notify::new());
        let events = github.events("x", &wake);
        assert!(
            tokio::time::timeout(Duration::from_millis(200), events)
                .await
                .is_err()
        );
        assert_eq!(
            github.attach("s1").await.unwrap_err(),
            Failure::Again(Duration::ZERO)
        );
    }

    #[test]
    fn leaves_out_other_hosts() {
        let github = GitHub::new("https://github.example.com/api/v3", String::new()).unwrap();
        let listener = listen(&github, &pr());
        assert_eq!(
            listener.stopped().as_deref(),
            Some("GitHub's event subscriptions are only on github.com")
        );
    }
}
