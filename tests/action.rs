//! The metadata of the GitHub Action, as the Marketplace checks it.

/// The top-level `description` of `action.yml`, a folded block, as one line.
fn description(action: &str) -> String {
    let mut lines = action.lines().skip_while(|l| *l != "description: >-");
    lines
        .next()
        .expect("action.yml has a top-level folded description");
    lines
        .take_while(|l| l.starts_with("  "))
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn the_description_fits_the_marketplace() {
    let action = include_str!("../action.yml");
    let description = description(action);
    assert_ne!(description, "");
    // The Marketplace refuses to publish a description of 125 characters or more.
    assert!(
        description.chars().count() < 125,
        "{} characters: {description}",
        description.chars().count()
    );
}
