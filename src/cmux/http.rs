//! The server of the page: it answers this machine only, only under its own
//! name, and only to who knows the key in the address.

use std::convert::Infallible;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};

use futures_util::Stream;
use http_body_util::combinators::UnsyncBoxBody;
use http_body_util::{BodyExt, Full, Limited, StreamBody};
use hyper::body::{Body, Bytes, Frame, Incoming};
use hyper::header::{HeaderName, HeaderValue};
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::Value;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::spawn_local;

use super::serve::Hub;
use crate::plugin::vscode::FILES;

type Reply = Response<UnsyncBoxBody<Bytes, Infallible>>;

/// What the page may ask the overview for, and whether it is in sight.
const ASKS: [&str; 13] = [
    "look", "sample", "tab", "switch", "reset", "select", "remove", "pr", "check", "finding",
    "page", "session", "tree",
];

const MAX_BODY: usize = 64 * 1024;

const PAGE: &str = r#"<!DOCTYPE html><html lang="en"><head><meta charset="utf-8"><title>Review loop</title>
<link rel="stylesheet" href="theme.css"><link rel="stylesheet" href="view.css"></head><body><div id="app"></div>
<script src="bridge.js"></script><script src="parts.js"></script><script src="card.js"></script><script src="details.js"></script><script src="view.js"></script></body></html>"#;

const HEADERS: [(&str, &str); 5] = [
    ("cache-control", "no-store"),
    ("referrer-policy", "no-referrer"),
    ("x-content-type-options", "nosniff"),
    ("x-frame-options", "DENY"),
    (
        "content-security-policy",
        "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'",
    ),
];

fn reply<B>(code: StatusCode, kind: &'static str, body: B) -> Reply
where
    B: Body<Data = Bytes, Error = Infallible> + Send + 'static,
{
    let mut reply = Response::new(body.boxed_unsync());
    *reply.status_mut() = code;
    let headers = reply.headers_mut();
    for (name, value) in HEADERS.into_iter().chain([("content-type", kind)]) {
        headers.insert(
            HeaderName::from_static(name),
            HeaderValue::from_static(value),
        );
    }
    reply
}

fn plain(code: StatusCode) -> Reply {
    reply(code, "text/plain", Full::default())
}

/// Compares in a time that tells nothing of where they differ.
fn is_same(a: &str, b: &str) -> bool {
    let differ = |(a, b): (u8, u8)| a ^ b;
    a.len() == b.len() && a.bytes().zip(b.bytes()).map(differ).fold(0, |x, y| x | y) == 0
}

/// A file of the page and its type.
fn file(name: &str) -> Option<(&'static str, &'static str)> {
    let text = match name {
        "" => return Some(("text/html; charset=utf-8", PAGE)),
        "theme.css" => include_str!("page/theme.css"),
        "bridge.js" => include_str!("page/bridge.js"),
        _ => {
            let path = format!("media/{name}");
            FILES.iter().find(|(own, _)| *own == path)?.1
        }
    };
    let kind = match name.rsplit('.').next()? {
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        _ => "image/svg+xml",
    };
    Some((kind, text))
}

/// Serves `hub` until the server ends.
pub(super) async fn accept(listener: TcpListener, hub: Rc<Hub>) {
    loop {
        // A connection that failed is none; the next one may work.
        let accepted = listener.accept().await;
        let _ = accepted.map(|(stream, _)| spawn_local(connection(stream, hub.clone())));
    }
}

async fn connection(stream: TcpStream, hub: Rc<Hub>) {
    let answer = service_fn(move |request| {
        let hub = hub.clone();
        async move { Ok::<_, Infallible>(answer(request, &hub).await) }
    });
    let server = hyper::server::conn::http1::Builder::new();
    // It ends with an error when the page goes away.
    let _ = server.serve_connection(TokioIo::new(stream), answer).await;
}

async fn answer(request: Request<Incoming>, hub: &Rc<Hub>) -> Reply {
    let header = |name: &str| request.headers().get(name).and_then(|v| v.to_str().ok());
    let own = format!("127.0.0.1:{}", hub.port);
    let path = request.uri().path().trim_start_matches('/');
    let (key, name) = path.split_once('/').unwrap_or((path, "?"));
    // The name keeps out pages that point their own name at this machine.
    if header("host") != Some(own.as_str()) || !is_same(key, &hub.key) {
        return plain(StatusCode::NOT_FOUND);
    }
    if request.method() == Method::GET {
        if name == "events" {
            return reply(StatusCode::OK, "text/event-stream", events(hub));
        }
        return match file(name) {
            Some((kind, text)) => reply(StatusCode::OK, kind, Full::from(text)),
            None => plain(StatusCode::NOT_FOUND),
        };
    }
    // Other pages can send here too, but not as this one.
    let is_own = header("origin") == Some(format!("http://{own}").as_str());
    if request.method() != Method::POST || !is_own {
        return plain(StatusCode::FORBIDDEN);
    }
    let name = name.to_owned();
    let body = Limited::new(request.into_body(), MAX_BODY).collect().await;
    let message = body
        .ok()
        .and_then(|body| serde_json::from_slice::<Value>(&body.to_bytes()).ok());
    let Some(message) = message else {
        return plain(StatusCode::BAD_REQUEST);
    };
    plain(post(&name, &message, hub).await)
}

async fn post(name: &str, message: &Value, hub: &Hub) -> StatusCode {
    let what = message["do"].as_str().unwrap_or_default();
    match name {
        "act" if ASKS.contains(&what) => {
            hub.say(message);
            StatusCode::NO_CONTENT
        }
        // From `rlp open`: shows a pull request, if the overview can.
        "show" => match message["pr"].as_str() {
            Some(pr) if hub.show(pr).await => StatusCode::NO_CONTENT,
            _ => StatusCode::NOT_FOUND,
        },
        "quit" => {
            hub.quit.notify_one();
            StatusCode::NO_CONTENT
        }
        _ => StatusCode::BAD_REQUEST,
    }
}

/// The states for a page, the latest first, until the page goes away.
struct Events {
    states: Pin<Box<dyn Stream<Item = String> + Send>>,
    /// Counts the pages: it is dropped with the connection.
    _page: watch::Receiver<()>,
}

impl Stream for Events {
    type Item = Result<Frame<Bytes>, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let next = self.states.as_mut().poll_next(cx);
        next.map(|state| state.map(|s| Ok(Frame::data(format!("data: {s}\n\n").into()))))
    }
}

fn events(hub: &Hub) -> StreamBody<Events> {
    let mut states = hub.state.subscribe();
    // What shows now comes first.
    states.mark_changed();
    let states = futures_util::stream::unfold(states, |mut states| async {
        states.changed().await.ok()?;
        let state = states.borrow_and_update().clone();
        Some((state, states))
    });
    StreamBody::new(Events {
        states: Box::pin(states),
        _page: hub.pages.subscribe(),
    })
}
