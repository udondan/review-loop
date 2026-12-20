//! The stream of a subscription: server-sent events, taken apart.

use std::mem;
use std::time::Duration;

use reqwest::Response;
use serde::Deserialize;
use tokio::sync::Notify;

/// The type of the frame that ends a stream.
pub(super) const END_FRAME: &str = "github.stream.end";

/// GitHub sends a heartbeat every 9 seconds: a stream without anything for
/// this long is dead.
const IDLE: Duration = Duration::from_secs(45);

/// How a stream ended.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum End {
    /// Attach again.
    Again,
    /// The subscription expired: subscribe again.
    Resubscribe,
    /// Stop listening, for this reason.
    Stop(String),
}

/// What the stream sent.
#[derive(Debug, PartialEq, Eq)]
enum Item {
    /// A comment, such as a heartbeat.
    Comment,
    /// An event, of the type `event`, empty if it has none.
    Frame { event: String, data: String },
}

/// Takes server-sent events apart, chunk by chunk.
#[derive(Debug, Default)]
struct Frames {
    line: Vec<u8>,
    event: String,
    data: String,
    has_data: bool,
}

impl Frames {
    /// What the lines that `chunk` completes send.
    fn push(&mut self, chunk: &[u8]) -> Vec<Item> {
        let mut items = Vec::new();
        for &byte in chunk {
            if byte == b'\n' {
                let line = mem::take(&mut self.line);
                items.extend(self.line_done(&line));
            } else {
                self.line.push(byte);
            }
        }
        items
    }

    fn line_done(&mut self, line: &[u8]) -> Option<Item> {
        let line = String::from_utf8_lossy(line.strip_suffix(b"\r").unwrap_or(line));
        if line.is_empty() {
            // A frame without data is no event.
            let event = mem::take(&mut self.event);
            let data = mem::take(&mut self.data);
            return mem::take(&mut self.has_data).then_some(Item::Frame { event, data });
        }
        if line.starts_with(':') {
            return Some(Item::Comment);
        }
        let (field, value) = line
            .split_once(':')
            .map_or((&*line, ""), |(f, v)| (f, v.strip_prefix(' ').unwrap_or(v)));
        match field {
            "event" => value.clone_into(&mut self.event),
            "data" => {
                if mem::replace(&mut self.has_data, true) {
                    self.data.push('\n');
                }
                self.data.push_str(value);
            }
            _ => {}
        }
        None
    }
}

/// The end frame of a stream.
#[derive(Deserialize)]
struct StreamEnd {
    outcome: String,
    #[serde(default)]
    reason: String,
}

/// How the stream ends with the end frame `data`.
pub(super) fn ending(data: &str) -> End {
    let Ok(end) = serde_json::from_str::<StreamEnd>(data) else {
        return End::Again;
    };
    match (end.outcome.as_str(), end.reason.as_str()) {
        ("reconnect", _) => End::Again,
        ("subscription_ended", "expired") => End::Resubscribe,
        (outcome, reason) => End::Stop(format!(
            "GitHub ended the event stream: {outcome} ({reason})"
        )),
    }
}

/// Reads the stream `response` until it ends, and wakes `wake` up at each
/// event; how it ended, and whether it sent anything.
pub(super) async fn read(mut response: Response, wake: &Notify) -> (End, bool) {
    let mut frames = Frames::default();
    let mut delivered = false;
    loop {
        let Ok(Ok(Some(chunk))) = tokio::time::timeout(IDLE, response.chunk()).await else {
            return (End::Again, delivered);
        };
        for item in frames.push(&chunk) {
            delivered = true;
            match item {
                Item::Comment => {}
                Item::Frame { event, data } if event == END_FRAME => {
                    return (ending(&data), delivered);
                }
                Item::Frame { .. } => wake.notify_one(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(event: &str, data: &str) -> Item {
        Item::Frame {
            event: event.to_owned(),
            data: data.to_owned(),
        }
    }

    #[test]
    fn takes_frames_apart_across_chunks() {
        let mut frames = Frames::default();
        assert_eq!(frames.push(b": heartbeat\n"), vec![Item::Comment]);
        assert_eq!(frames.push(b"event: ping\r\nda"), vec![]);
        assert_eq!(frames.push(b"ta: {\"a\":1}\ndata:2\n"), vec![]);
        assert_eq!(
            frames.push(b"id: 7\nretry\n\n"),
            vec![frame("ping", "{\"a\":1}\n2")]
        );
        assert_eq!(frames.push(b"data: x\n\n"), vec![frame("", "x")]);
        // A frame without data is no event, and forgets its type.
        assert_eq!(
            frames.push(b"event: nothing\n\ndata: y\n\n"),
            vec![frame("", "y")]
        );
    }

    #[test]
    fn tells_how_a_stream_ends() {
        assert_eq!(
            ending(r#"{"outcome":"reconnect","reason":"x"}"#),
            End::Again
        );
        assert_eq!(
            ending(r#"{"outcome":"subscription_ended","reason":"expired"}"#),
            End::Resubscribe
        );
        assert_eq!(
            ending(r#"{"outcome":"subscription_ended","reason":"deleted"}"#),
            End::Stop("GitHub ended the event stream: subscription_ended (deleted)".to_owned())
        );
        assert_eq!(ending("not json"), End::Again);
    }
}
