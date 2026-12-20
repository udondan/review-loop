//! Wakes `watch` up when the forge tells of a change.

use anyhow::Result;

use super::{Event, Options, Seen};
use crate::app::Ctx;
use crate::config::EventsChoice;
use crate::forge::Forge;

/// Starts to listen for changes of the pull request after the first poll,
/// unless `events` is off or this is a dry run: listening subscribes to the
/// changes, which writes. With `events` on, warns once when the forge tells
/// of no changes.
pub(super) fn listen<F: Forge>(
    ctx: &Ctx<'_, F>,
    options: &Options<'_>,
    seen: &mut Seen,
    emit: &mut dyn FnMut(&Event) -> Result<()>,
) -> Result<()> {
    let events = options.events;
    if events == EventsChoice::Off || options.dry_run {
        return Ok(());
    }
    let listener = seen
        .listener
        .get_or_insert_with(|| ctx.forge.listen(ctx.pr));
    if let Some(reason) = listener.stopped()
        && events == EventsChoice::On
    {
        emit(&Event::Warning {
            message: format!("watch only polls: {reason}"),
        })?;
    }
    Ok(())
}
