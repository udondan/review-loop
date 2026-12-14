//! Merges a pull request, but only the head that `ready` found ready.

use anyhow::{Result, bail};
use serde::Serialize;

use super::Ctx;
use super::ready::{self, Readiness};
use crate::config::MergeChoice;
use crate::forge::{Forge, MergeMessage, MergeMethod, Merged};

/// How `merge` works.
#[derive(Debug, Default, Clone, Copy)]
pub struct Options<'a> {
    /// What the pull request must come to.
    pub ready: ready::Options<'a>,
    /// The method. Default: the configuration.
    pub method: Option<MergeChoice>,
    pub message: MergeMessage<'a>,
    /// Only report what would happen; merge nothing.
    pub dry_run: bool,
}

/// What came of `merge`.
#[derive(Debug, Serialize)]
pub struct Merge {
    pub outcome: Outcome,
    /// The method used, or that would be.
    pub method: Option<MergeMethod>,
    /// The commit the merge made.
    pub sha: Option<String>,
    /// Why the forge refused to merge.
    pub message: Option<String>,
    pub readiness: Readiness,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Merged,
    /// It would be merged, without `dry_run`.
    DryRun,
    /// It is not ready; nothing was merged.
    NotReady,
    /// The forge would not merge it.
    Refused,
}

impl Outcome {
    /// Whether it was or would be merged.
    #[must_use]
    pub fn merged(self) -> bool {
        matches!(self, Self::Merged | Self::DryRun)
    }
}

/// Merges the pull request if it is ready, and only the head that was
/// checked: if someone pushes in between, the forge refuses.
pub async fn merge<F: Forge>(ctx: &Ctx<'_, F>, options: &Options<'_>) -> Result<Merge> {
    let readiness = ready::ready(ctx, &options.ready).await?;
    let mut merge = Merge {
        outcome: Outcome::NotReady,
        method: None,
        sha: None,
        message: None,
        readiness,
    };
    if !merge.readiness.ready {
        return Ok(merge);
    }
    // The readiness of a closed pull request can still pass.
    if !ctx.forge.pull(ctx.pr).await?.open {
        merge.outcome = Outcome::Refused;
        merge.message = Some("the pull request is closed".to_owned());
        return Ok(merge);
    }
    let choice = options.method.unwrap_or(ctx.config.merge.method);
    let method = match choice.method() {
        Some(method) => method,
        None => match ctx.forge.merge_methods(ctx.pr).await?.first() {
            Some(method) => *method,
            None => bail!("the repository allows no merge method, or the token can't see them"),
        },
    };
    merge.method = Some(method);
    let message = options.message;
    if method == MergeMethod::Rebase && (message.subject.is_some() || message.body.is_some()) {
        bail!("a rebase makes no merge commit, so it takes no subject or body");
    }
    if options.dry_run {
        // Only the merge itself would tell that GitHub refuses the method.
        let allowed =
            choice.method().is_none() || ctx.forge.merge_methods(ctx.pr).await?.contains(&method);
        merge.outcome = if allowed {
            Outcome::DryRun
        } else {
            merge.message = Some(format!(
                "the repository does not allow {} merges",
                method.as_str()
            ));
            Outcome::Refused
        };
        return Ok(merge);
    }
    let head = merge.readiness.head.clone();
    match ctx
        .forge
        .merge(ctx.pr, &head, method, options.message)
        .await?
    {
        Merged::Done(sha) => {
            merge.outcome = Outcome::Merged;
            merge.sha = Some(sha);
        }
        Merged::Refused(message) => {
            merge.outcome = Outcome::Refused;
            merge.message = Some(message);
        }
    }
    Ok(merge)
}
