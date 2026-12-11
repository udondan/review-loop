//! `agent-instructions`: the skill for coding agents as plain Markdown.

mod common;

use common::Setup;
use review_loop::cli::agent_instructions;

const SKILL: &str = include_str!("../skills/pr-review-loop/SKILL.md");

#[tokio::test]
async fn prints_the_skill_without_its_front_matter() {
    let setup = Setup::new("http://127.0.0.1:9");
    let out = setup.run(&["agent-instructions"]).await.unwrap();
    assert_eq!(out, agent_instructions());
    assert!(out.starts_with("# Review loop with rlp\n"));
    assert!(SKILL.starts_with("---\nname: pr-review-loop\ndescription: "));
    assert!(SKILL.ends_with(&out));
    for command in [
        "rlp watch",
        "rlp fixed",
        "rlp reject",
        "rlp ready",
        "rlp report",
    ] {
        assert!(out.contains(command), "{command}");
    }
}
