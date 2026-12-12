//! How a review is asked for again after a push.

use serde::Deserialize;

/// How `rlp request` asks a bot for a review.
///
/// No `deny_unknown_fields`: configuration files are merged key by key, so a
/// file that switches the mode may leave the field of the other mode behind.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Request {
    /// The bot reviews every push by itself.
    #[default]
    Auto,
    /// The bot is never asked.
    Off,
    /// A comment on the conversation asks for the review.
    Comment { comment: String },
    /// The bot is requested as a reviewer.
    Reviewer { reviewer: String },
    /// A label on the pull request asks for the review.
    Label { label: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Request {
        #[derive(Deserialize)]
        struct Wrap {
            request: Request,
        }
        toml::from_str::<Wrap>(text).unwrap().request
    }

    #[test]
    fn reads_every_mode() {
        assert_eq!(parse("request = { mode = \"auto\" }"), Request::Auto);
        assert_eq!(parse("request = { mode = \"off\" }"), Request::Off);
        assert_eq!(
            parse("request = { mode = \"comment\", comment = \"@bot review\" }"),
            Request::Comment {
                comment: "@bot review".to_owned()
            }
        );
        assert_eq!(
            parse("request = { mode = \"reviewer\", reviewer = \"bot\" }"),
            Request::Reviewer {
                reviewer: "bot".to_owned()
            }
        );
        assert_eq!(
            parse("request = { mode = \"label\", label = \"review\", comment = \"left\" }"),
            Request::Label {
                label: "review".to_owned()
            }
        );
    }

    #[test]
    fn a_mode_needs_its_field() {
        #[derive(Debug, Deserialize)]
        #[allow(dead_code)]
        struct Wrap {
            request: Request,
        }
        assert!(toml::from_str::<Wrap>("request = { mode = \"comment\" }").is_err());
        assert!(toml::from_str::<Wrap>("request = { mode = \"later\" }").is_err());
    }
}
