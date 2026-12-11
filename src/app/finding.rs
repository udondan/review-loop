//! The findings on a pull request and their IDs.

use std::fmt;
use std::str::FromStr;

use anyhow::anyhow;

use crate::bots::{Bots, Part, Place};
use crate::forge::{Comment, Thread};
use crate::pr_ref::PrRef;
use crate::store::Source;

/// The ID of a finding: `<id>` for a review thread, by its first comment,
/// or a comment on the conversation; `<id>.<n>` for the `n`th finding in a
/// review or comment that holds several.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FindingId {
    pub comment: u64,
    /// Counted from 1.
    pub part: Option<usize>,
}

impl FromStr for FindingId {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid = || format!("{text:?} is not a finding: use <id> or <id>.<n>");
        let (comment, part) = match text.split_once('.') {
            Some((comment, part)) => {
                let part = part.parse().ok().filter(|&n| n > 0).ok_or_else(invalid)?;
                (comment, Some(part))
            }
            None => (text, None),
        };
        let comment = comment.parse().map_err(|_| invalid())?;
        Ok(Self { comment, part })
    }
}

impl fmt::Display for FindingId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.part {
            Some(n) => write!(f, "{}.{n}", self.comment),
            None => write!(f, "{}", self.comment),
        }
    }
}

/// A finding on the pull request.
#[derive(Debug, Clone)]
pub(super) enum Finding {
    /// A review thread, found by its first comment.
    Thread(Thread),
    /// A comment on the conversation.
    Comment(Comment),
    /// One finding in a review or comment that holds several.
    Part {
        comment: Comment,
        place: Place,
        n: usize,
        part: Part,
    },
}

impl Finding {
    pub(super) fn comment(&self) -> &Comment {
        match self {
            Self::Thread(thread) => &thread.comments[0],
            Self::Comment(comment) | Self::Part { comment, .. } => comment,
        }
    }

    pub(super) fn id(&self) -> String {
        match self {
            Self::Part { comment, n, .. } => format!("{}.{n}", comment.id),
            _ => self.comment().id.to_string(),
        }
    }

    pub(super) fn text(&self) -> &str {
        match self {
            Self::Part { part, .. } => &part.text,
            _ => &self.comment().body,
        }
    }

    pub(super) fn source(&self) -> Source {
        match self {
            Self::Thread(_) => Source::Thread,
            Self::Comment(_)
            | Self::Part {
                place: Place::IssueComments,
                ..
            } => Source::IssueComment,
            Self::Part {
                place: Place::Reviews,
                ..
            } => Source::ReviewBody,
        }
    }

    pub(super) fn place(&self) -> (Option<String>, Option<u64>) {
        match self {
            Self::Thread(thread) => (thread.path.clone(), thread.line),
            Self::Comment(_) => (None, None),
            Self::Part { part, .. } => (part.path.clone(), part.line),
        }
    }
}

/// The findings in `comment` by the split rules of its bot, as `place`.
pub(super) fn parts(bots: Bots<'_>, comment: &Comment, place: Place) -> Vec<Finding> {
    let Some((_, spec)) = comment.author.as_deref().and_then(|a| bots.identify(a)) else {
        return Vec::new();
    };
    spec.parts(place, &comment.body)
        .into_iter()
        .zip(1..)
        .map(|(part, n)| Finding::Part {
            comment: comment.clone(),
            place,
            n,
            part,
        })
        .collect()
}

/// The `n`th finding of the review or comment `id`.
pub(super) fn part_of(
    bots: Bots<'_>,
    comments: &[Comment],
    place: Place,
    id: FindingId,
) -> Option<Finding> {
    let comment = comments.iter().find(|c| c.id == id.comment)?;
    parts(bots, comment, place)
        .into_iter()
        .nth(id.part?.checked_sub(1)?)
}

/// The finding `id` among what was read from the pull request.
pub(super) fn lookup(
    bots: Bots<'_>,
    threads: &[Thread],
    comments: &[Comment],
    reviews: &[Comment],
    id: FindingId,
) -> Option<Finding> {
    if id.part.is_some() {
        return part_of(bots, comments, Place::IssueComments, id)
            .or_else(|| part_of(bots, reviews, Place::Reviews, id));
    }
    threads
        .iter()
        .find(|t| t.comments.first().is_some_and(|c| c.id == id.comment))
        .map(|t| Finding::Thread(t.clone()))
        .or_else(|| {
            let comment = comments.iter().find(|c| c.id == id.comment)?;
            Some(Finding::Comment(comment.clone()))
        })
}

pub(super) fn missing(pr: &PrRef, id: FindingId) -> anyhow::Error {
    match id.part {
        None => {
            anyhow!("{pr} has no review thread that starts with comment {id} and no comment {id}")
        }
        Some(n) => anyhow!(
            "{pr} has no comment or review {} with a finding {n}",
            id.comment
        ),
    }
}
