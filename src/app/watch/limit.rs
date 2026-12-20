//! What `rlp watch` does when GitHub's rate limit is used up: it waits for
//! the reset instead of counting a failed poll.

use std::time::Duration;

use jiff::Timestamp;

use super::Event;
use crate::forge::RateLimited;

/// When the rate limit resets, and what to report, if `err` tells of one.
pub(super) fn limited(err: &anyhow::Error) -> Option<(Timestamp, Event)> {
    let until = err.downcast_ref::<RateLimited>()?.until;
    let message = format!("{err:#}");
    Some((until, Event::Limited { until, message }))
}

/// How long to wait until the rate limit resets at `reset`: a second more,
/// since GitHub's clock may be a little behind.
pub(super) fn left(reset: Timestamp) -> Duration {
    let left = Duration::try_from(reset.duration_since(Timestamp::now()));
    left.map_or(Duration::ZERO, |left| left + Duration::from_secs(1))
}
