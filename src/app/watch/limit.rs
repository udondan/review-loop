//! What `rlp watch` does when GitHub's rate limit is used up: it waits for
//! the reset instead of counting a failed poll.

use std::time::Duration;

use jiff::Timestamp;
use tokio::time::Instant;

use super::Event;
use super::pace::pause;
use crate::forge::RateLimited;

/// When the rate limit resets, and what to report, if `err` tells of one.
pub(super) fn limited(err: &anyhow::Error) -> Option<(Timestamp, Event)> {
    let until = err.downcast_ref::<RateLimited>()?.until;
    let message = format!("{err:#}");
    Some((until, Event::Limited { until, message }))
}

/// Waits until the rate limit that resets at `reset` is over, if there is
/// one; returns whether that was before the `deadline`. It waits a second
/// more, since GitHub's clock may be a little behind.
pub(super) async fn over(reset: Option<Timestamp>, deadline: Option<Instant>) -> bool {
    let left = reset.map(|reset| Duration::try_from(reset.duration_since(Timestamp::now())));
    // A reset that is past leaves a negative time, which is no `Duration`.
    let Some(Ok(left)) = left else {
        return true;
    };
    pause(left + Duration::from_secs(1), deadline, None).await
}
