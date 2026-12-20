//! What the rules and the protection of a branch on GitHub want before a
//! merge.

use serde::Deserialize;

use super::BaseRules;

/// A rule of a branch, from a ruleset.
#[derive(Deserialize)]
pub(super) struct BranchRule {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    parameters: Option<RuleParameters>,
}

#[derive(Deserialize)]
struct RuleParameters {
    #[serde(default)]
    strict_required_status_checks_policy: bool,
    #[serde(default)]
    required_status_checks: Vec<RequiredCheck>,
}

#[derive(Deserialize)]
struct RequiredCheck {
    context: String,
}

/// The required checks of a branch protection.
#[derive(Default, Deserialize)]
pub(super) struct RequiredChecks {
    strict: bool,
    #[serde(default)]
    contexts: Vec<String>,
}

/// What the `rules` of a branch want together.
pub(super) fn wanted(rules: Vec<BranchRule>) -> BaseRules {
    rules
        .into_iter()
        .filter(|rule| rule.kind == "required_status_checks")
        .filter_map(|rule| rule.parameters)
        .fold(BaseRules::default(), |wanted, rule| {
            let checks = rule.required_status_checks.into_iter();
            wanted.and(RequiredChecks {
                strict: rule.strict_required_status_checks_policy,
                contexts: checks.map(|c| c.context).collect(),
            })
        })
}

impl BaseRules {
    /// These rules and the `required` checks together, each check once.
    pub(super) fn and(mut self, required: RequiredChecks) -> Self {
        self.up_to_date |= required.strict;
        self.checks.extend(required.contexts);
        self.checks.sort_unstable();
        self.checks.dedup();
        self
    }
}
