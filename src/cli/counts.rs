//! Counts per bot on the command line, as `bot=n`.

/// Parses `bot=n` with an n of at least 1.
pub(super) fn limit(text: &str) -> Result<(String, u32), String> {
    let limit = streak(text)?;
    if limit.1 == 0 {
        return Err(crate::bots::NO_REVIEWS.to_owned());
    }
    Ok(limit)
}

/// Parses `bot=n`.
pub(super) fn streak(text: &str) -> Result<(String, u32), String> {
    let (bot, n) = text
        .split_once('=')
        .ok_or_else(|| format!("expected bot=n, got {text:?}"))?;
    let n = n.parse().map_err(|_| format!("not a count: {n:?}"))?;
    Ok((bot.to_owned(), n))
}
