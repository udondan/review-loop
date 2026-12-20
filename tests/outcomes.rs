//! The results the built-in bot adapters read from the texts the bots use,
//! also those that no recorded pull request holds.

use review_loop::bots::CommentKind;
use review_loop::bots::ReportedIn::{self, Checks, IssueComments, Reviews};
use review_loop::config::{Config, UserFile};

/// The bot, where it writes, what it writes and the state that means.
const TEXTS: [(&str, ReportedIn, &str, Option<&str>); 54] = [
    (
        "sourcery",
        Checks,
        "Sourcery review\n⏭️ Skipped\nSourcery has reached its review limit for now, so it did \
         not review this pull request.\n\n<!--\n<agent_instructions>\nSourcery did not review \
         this pull request, for the reason given above. Tell the user that reason, including \
         any wait or upgrade link it gives. Do not request a review yourself, and take no \
         other action on it.\n</agent_instructions>\n-->",
        Some("quota"),
    ),
    (
        "claude",
        Checks,
        "Claude Code Review\nCode review found no issues\n",
        Some("clean"),
    ),
    (
        "claude",
        Checks,
        "Claude Code Review\nCode review found 2 important issues\n",
        Some("findings"),
    ),
    (
        "claude",
        Checks,
        "Claude Code Review\nCode review not repeated — earlier findings still open\n",
        Some("findings"),
    ),
    (
        "claude",
        Checks,
        "Claude Code Review\nCode review skipped — no new changes\n",
        Some("clean"),
    ),
    (
        "claude",
        Checks,
        "Claude Code Review\nCode review completed\nThe review found nothing new to report.",
        Some("clean"),
    ),
    (
        "claude",
        Checks,
        "Another check\nCode review found no issues\n",
        None,
    ),
    (
        "claude",
        Reviews,
        "**Code review skipped:** your organization has reached its monthly spend limit",
        Some("quota"),
    ),
    (
        "claude",
        IssueComments,
        "Looks good.\n\nReview result: no issues found in 0123abc\n",
        Some("clean"),
    ),
    (
        "claude",
        IssueComments,
        "Two problems, see the inline comments.\n\nReview result: 2 issues found in 0123abc",
        Some("findings"),
    ),
    (
        "claude",
        IssueComments,
        "Review result: no issues found in the latest commit",
        None,
    ),
    (
        "coderabbit",
        Reviews,
        "**Actionable comments posted: 2**",
        Some("findings"),
    ),
    (
        "coderabbit",
        Reviews,
        "**Actionable comments posted (12)**",
        Some("findings"),
    ),
    (
        "coderabbit",
        Reviews,
        "**1 actionable comment inline**",
        Some("findings"),
    ),
    (
        "coderabbit",
        Reviews,
        "**Actionable comments posted: 0**",
        Some("clean"),
    ),
    (
        "coderabbit",
        Reviews,
        "**Actionable comments posted: 0**\n<summary>🧹 Nitpick comments (3)</summary>",
        Some("findings"),
    ),
    (
        "coderabbit",
        IssueComments,
        "Review rate limited.",
        Some("quota"),
    ),
    (
        "coderabbit",
        Checks,
        "CodeRabbit\nReview rate limited\n",
        Some("quota"),
    ),
    (
        "coderabbit",
        Checks,
        "CodeRabbit\nReview failed\n",
        Some("error"),
    ),
    (
        "coderabbit",
        Checks,
        "CodeRabbit\nReview skipped: 320 files exceed the limit of 300\n",
        Some("declined"),
    ),
    (
        "coderabbit",
        Checks,
        "CodeRabbit\nReview skipped: automatic reviews are paused\n",
        None,
    ),
    (
        "coderabbit",
        Checks,
        "CodeRabbit\nFinished\n",
        Some("clean"),
    ),
    (
        "copilot",
        Reviews,
        "<strong>3 open issues</strong>",
        Some("findings"),
    ),
    ("copilot", Reviews, "**No open issues** 🎉", Some("clean")),
    (
        "copilot",
        Reviews,
        "Copilot reviewed 4 out of 4 changed files in this pull request and generated no comments.",
        Some("clean"),
    ),
    (
        "copilot",
        Reviews,
        "Copilot reviewed 4 out of 4 changed files in this pull request and generated 1 comment.",
        Some("findings"),
    ),
    (
        "copilot",
        Reviews,
        "Copilot encountered an error and was unable to review this pull request.",
        Some("error"),
    ),
    (
        "copilot",
        Reviews,
        "Copilot wasn't able to review any files in this pull request.",
        Some("declined"),
    ),
    (
        "cubic",
        Checks,
        "cubic · AI code reviewer\nAI review completed\n3 issues found across 7 files.",
        Some("findings"),
    ),
    (
        "cubic",
        Checks,
        "cubic · AI code reviewer\nAI review completed\n10 issues found across 7 files.",
        Some("findings"),
    ),
    (
        "cubic",
        Checks,
        "cubic · AI code reviewer\nAI review completed\n0 issues found across 7 files.",
        Some("clean"),
    ),
    (
        "cubic",
        Checks,
        "cubic · AI code reviewer\nAI review completed\n2 existing issues remain and 0 new issues",
        Some("findings"),
    ),
    (
        "cubic",
        Checks,
        "cubic · AI code reviewer\nAI review not needed for merge commit\n",
        Some("clean"),
    ),
    (
        "cubic",
        Checks,
        "cubic · AI code reviewer\nAI review line limit reached\n",
        Some("quota"),
    ),
    (
        "cursor",
        Checks,
        "Cursor Bugbot\nBugbot Review\nBugbot completed review - no issues found!",
        Some("clean"),
    ),
    (
        "cursor",
        Checks,
        "Cursor Bugbot\nBugbot Review\nBugbot completed review and found 1 potential issue",
        Some("findings"),
    ),
    (
        "cursor",
        Checks,
        "Cursor Bugbot\nBugbot Review\nBugbot skipped this commit because no file changed since the last review",
        Some("clean"),
    ),
    ("cursor", Checks, "Cursor Bugbot\nError\n", Some("error")),
    (
        "cursor",
        Checks,
        "Cursor Automation: Assign reviewers\nDone\n",
        None,
    ),
    (
        "gemini",
        Reviews,
        "## Code Review\n\nThis changes a lot. I have no feedback to provide.",
        Some("clean"),
    ),
    (
        "gemini",
        Reviews,
        "## Code Review\n\nThis changes a lot. One comment is critical.",
        Some("findings"),
    ),
    (
        "gemini",
        IssueComments,
        "You have reached your daily quota limit.",
        Some("quota"),
    ),
    (
        "graphite",
        Checks,
        "Graphite / AI Reviews\nAI Reviews\nAI review ran and left 0 comments",
        Some("clean"),
    ),
    (
        "graphite",
        Checks,
        "Graphite / AI Reviews\nAI Reviews\nAI review ran and left 1 comment",
        Some("findings"),
    ),
    (
        "graphite",
        Checks,
        "Graphite / AI Reviews\nAI Reviews\n>[!NOTE]\nThis PR does not match your org's AI review filters.",
        Some("declined"),
    ),
    (
        "graphite",
        Checks,
        "Graphite / AI Reviews\nAI Reviews\nAI code review did not run because this PR is too large.\n",
        Some("declined"),
    ),
    (
        "graphite",
        Checks,
        "Graphite / mergeability_check\n\n",
        None,
    ),
    (
        "greptile",
        Checks,
        "Greptile Review\nBase review\n5 files reviewed, 0 comments added.",
        Some("clean"),
    ),
    (
        "greptile",
        Checks,
        "Greptile Review\nBase review\n5 files reviewed, 10 comments added.",
        Some("findings"),
    ),
    (
        "qodo",
        IssueComments,
        "<h3>Code Review by Qodo</h3>\n<code>Bugs (0)</code> <code>Rule violations (1)</code>",
        Some("findings"),
    ),
    (
        "qodo",
        IssueComments,
        "<h3>Code Review by Qodo</h3>\n<code>Bugs (0)</code> <code>Rule violations (0)</code>",
        Some("clean"),
    ),
    (
        "qodo",
        IssueComments,
        "<h3>Code Review by Qodo</h3>\n<details><summary> 1. Wrong unit</summary></details>",
        Some("findings"),
    ),
    (
        "qodo",
        IssueComments,
        "<h3>Code Review by Qodo</h3>\nGreat, no issues found!",
        Some("clean"),
    ),
    (
        "qodo",
        IssueComments,
        "Qodo reviews are paused",
        Some("quota"),
    ),
];

#[test]
fn built_in_adapters_read_the_results() {
    let dir = tempfile::TempDir::new().unwrap();
    let config = Config::load(UserFile::Default(None), dir.path()).unwrap();
    for (bot, place, text, state) in TEXTS {
        let verdict = config.bots[bot].verdict(place, text);
        assert_eq!(verdict.map(|v| v.state.as_str()), state, "{bot}: {text}");
    }
}

#[test]
fn claude_reads_the_result_line_of_the_github_action() {
    let dir = tempfile::TempDir::new().unwrap();
    let config = Config::load(UserFile::Default(None), dir.path()).unwrap();
    let claude = &config.bots["claude"];
    let summary = "All fine.\n\nReview result: no issues found in 0123abcdef\n";
    let verdict = claude.verdict(IssueComments, summary).unwrap();
    assert_eq!(verdict.commit.as_deref(), Some("0123abcdef"));
    assert!(claude.takes_part(summary));
    assert_eq!(
        claude.classify_issue_comment(summary),
        CommentKind::NotFinding
    );
    let quoted = "Last time:\n```\nReview result: no issues found in 0123abc\n```\n\nReview result: 2 issues found in 4567def\n";
    let verdict = claude.verdict(IssueComments, quoted).unwrap();
    assert_eq!(verdict.state.as_str(), "findings");
    assert_eq!(verdict.commit.as_deref(), Some("4567def"));
    assert!(verdict.needs_finding);
    assert!(claude.is_working(IssueComments, "Claude Code is working…"));
    assert!(!claude.takes_part("Thanks for the pull request!"));
}
