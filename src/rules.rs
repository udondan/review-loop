//! Rules: kinds of findings that are answered the same way on every pull
//! request. `rlp` never makes them up: they come from `rlp rule add`, or from
//! a rejection with `rlp rule promote`.
//!
//! The rules are in two files: yours (`rules.toml` next to the user
//! configuration) and those of the repository the command runs in
//! ([`REPO_FILE`]). Where both have a rule with the same ID, yours counts.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use regex::Regex;
use serde::{Deserialize, Serialize};
use toml::Table;

/// The name of your rules file, in the directory of the user configuration.
pub const USER_FILE: &str = "rules.toml";

/// The path of the rules of a repository, relative to its root.
pub const REPO_FILE: &str = ".github/review-loop-rules.toml";

/// A kind of finding and how it is answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub id: String,
    /// What the findings the rule covers are about.
    pub description: String,
    /// What they are answered with.
    pub reply: String,
    /// Only findings of this bot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot: Option<String>,
    /// Only findings in files that match this glob. `*` and `?` match within
    /// a folder, `**` across folders; a glob without `/` matches the file
    /// name in any folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// A finding the rule covers. A finding with the same text matches
    /// without asking the language model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub example: Option<String>,
}

/// Which file a rule is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    User,
    Repository,
}

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Repository => "repository",
        }
    }
}

/// A rule and the file it is in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Scoped {
    pub scope: Scope,
    #[serde(flatten)]
    pub rule: Rule,
}

/// Where the rules files are.
#[derive(Debug, Clone, Default)]
pub struct Files {
    /// Your rules file; `None` if there is no configuration directory.
    pub user: Option<PathBuf>,
    /// The root of the repository the command runs in.
    pub repo: Option<PathBuf>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RulesFile {
    #[serde(default, rename = "rule")]
    rules: Vec<Rule>,
}

impl Files {
    /// The rules file of `scope`.
    pub fn path(&self, scope: Scope) -> Result<PathBuf> {
        match scope {
            Scope::User => self
                .user
                .clone()
                .context("can't find the configuration directory"),
            Scope::Repository => self
                .repo
                .as_ref()
                .map(|root| root.join(REPO_FILE))
                .context("not in a git repository"),
        }
    }

    /// Every rule: yours first, then those of the repository.
    pub fn load(&self) -> Result<Vec<Scoped>> {
        let mut all = Vec::new();
        for scope in [Scope::User, Scope::Repository] {
            all.extend(
                self.read(scope)?
                    .into_iter()
                    .map(|rule| Scoped { scope, rule }),
            );
        }
        Ok(all)
    }

    /// The rules of `scope`; none if there is no file.
    fn read(&self, scope: Scope) -> Result<Vec<Rule>> {
        let table = match scope {
            Scope::User => match &self.user {
                Some(path) => crate::config::read(path, false)?,
                None => None,
            },
            Scope::Repository => match &self.repo {
                Some(root) => crate::config::read_in_repo(root, REPO_FILE)?,
                None => None,
            },
        };
        let Some(table) = table else {
            return Ok(Vec::new());
        };
        let path = self.path(scope)?;
        parse(table).with_context(|| format!("invalid rules in {}", path.display()))
    }

    /// Adds `rule` to the file of `scope`.
    pub fn add(&self, scope: Scope, rule: Rule) -> Result<()> {
        validate(&rule)?;
        let mut rules = self.read(scope)?;
        if rules.iter().any(|r| r.id == rule.id) {
            bail!("there is a {} rule {} already", scope.as_str(), rule.id);
        }
        rules.push(rule);
        self.write(scope, rules)
    }

    /// Removes the rule `id` from the file of `scope`.
    pub fn remove(&self, scope: Scope, id: &str) -> Result<Rule> {
        self.path(scope)?;
        let mut rules = self.read(scope)?;
        let Some(i) = rules.iter().position(|r| r.id == id) else {
            bail!("there is no {} rule {id}", scope.as_str());
        };
        let rule = rules.remove(i);
        self.write(scope, rules)?;
        Ok(rule)
    }

    fn write(&self, scope: Scope, rules: Vec<Rule>) -> Result<()> {
        let path = self.path(scope)?;
        let text = toml::to_string(&RulesFile { rules })?;
        let parent = path.parent().unwrap_or(Path::new("."));
        let write = || -> std::io::Result<()> {
            fs::create_dir_all(parent)?;
            // A repository can link its folder or the file elsewhere.
            if let Some(root) = self.repo.as_ref().filter(|_| scope == Scope::Repository) {
                let linked = path
                    .symlink_metadata()
                    .is_ok_and(|meta| meta.file_type().is_symlink());
                let resolved = parent
                    .canonicalize()?
                    .join(path.file_name().unwrap_or_default());
                if linked || resolved != root.canonicalize()?.join(REPO_FILE) {
                    return Err(std::io::Error::other("can't be a link"));
                }
            }
            fs::write(&path, text)
        };
        write().with_context(|| format!("can't write {}", path.display()))
    }
}

fn parse(table: Table) -> Result<Vec<Rule>> {
    let file: RulesFile = table.try_into()?;
    let mut ids = BTreeSet::new();
    for rule in &file.rules {
        validate(rule)?;
        if !ids.insert(&rule.id) {
            bail!("the rule {} is there twice", rule.id);
        }
    }
    Ok(file.rules)
}

fn validate(rule: &Rule) -> Result<()> {
    let id = &rule.id;
    let valid = id.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if !valid {
        bail!(
            "invalid rule ID {:?}: use letters, digits, '-', '_' and '.', starting with a letter or digit",
            id.escape_debug().to_string()
        );
    }
    if rule.description.trim().is_empty() {
        bail!("the rule {id} has no description");
    }
    if rule.reply.trim().is_empty() {
        bail!("the rule {id} has no reply");
    }
    Ok(())
}

/// The rules that count: of rules with the same ID, the first.
pub fn effective(rules: &[Scoped]) -> Vec<&Rule> {
    let mut ids = BTreeSet::new();
    rules
        .iter()
        .map(|s| &s.rule)
        .filter(|r| ids.insert(r.id.as_str()))
        .collect()
}

impl Rule {
    /// Whether the rule covers findings of `bot` in `path`.
    pub fn applies(&self, bot: Option<&str>, path: Option<&str>) -> bool {
        let bot_ok = self.bot.as_deref().is_none_or(|b| Some(b) == bot);
        let path_ok = self
            .path
            .as_deref()
            .is_none_or(|glob| path.is_some_and(|p| matches(glob, p)));
        bot_ok && path_ok
    }
}

/// Whether `path` matches `glob`.
fn matches(glob: &str, path: &str) -> bool {
    let path = path.trim_start_matches("./");
    let target = if glob.contains('/') {
        path
    } else {
        path.rsplit('/').next().unwrap_or(path)
    };
    to_regex(glob).is_match(target)
}

fn to_regex(glob: &str) -> Regex {
    let mut re = String::from("^");
    let mut rest = glob;
    while let Some(c) = rest.chars().next() {
        if let Some(r) = rest.strip_prefix("**/") {
            re.push_str("(?:.*/)?");
            rest = r;
            continue;
        }
        if let Some(r) = rest.strip_prefix("**") {
            re.push_str(".*");
            rest = r;
            continue;
        }
        match c {
            '*' => re.push_str("[^/]*"),
            '?' => re.push_str("[^/]"),
            c => re.push_str(&regex::escape(c.encode_utf8(&mut [0; 4]))),
        }
        rest = &rest[c.len_utf8()..];
    }
    re.push('$');
    Regex::new(&re).expect("an escaped glob is a valid regex")
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    fn rule(id: &str) -> Rule {
        Rule {
            id: id.into(),
            description: "Unwrap in tests.".into(),
            reply: "Fine in tests.".into(),
            bot: None,
            path: None,
            example: None,
        }
    }

    #[test]
    fn globs() {
        for (glob, path, expected) in [
            ("*.rs", "src/a.rs", true),
            ("*.rs", "a.rs", true),
            ("*.rs", "a.rsx", false),
            ("src/*.rs", "src/a.rs", true),
            ("src/*.rs", "src/b/a.rs", false),
            ("src/**/*.rs", "src/a.rs", true),
            ("src/**/*.rs", "src/b/c/a.rs", true),
            ("tests/**", "tests/a/b.rs", true),
            ("tests/**", "src/tests/b.rs", false),
            ("a?.rs", "ab.rs", true),
            ("a?.rs", "a/.rs", false),
            ("a.(rs)", "a.(rs)", true),
            ("a.(rs)", "aX(rs)", false),
            ("ünï/*.rs", "./ünï/x.rs", true),
        ] {
            assert_eq!(matches(glob, path), expected, "{glob} {path}");
        }
    }

    #[test]
    fn applies_to_its_bot_and_path() {
        let mut r = rule("a");
        assert!(r.applies(None, None));
        r.bot = Some("codex".into());
        assert!(r.applies(Some("codex"), None));
        assert!(!r.applies(Some("sourcery"), None) && !r.applies(None, None));
        r.path = Some("tests/**".into());
        assert!(r.applies(Some("codex"), Some("tests/a.rs")));
        assert!(!r.applies(Some("codex"), Some("src/a.rs")));
        assert!(!r.applies(Some("codex"), None));
    }

    #[test]
    fn the_first_rule_of_an_id_counts() {
        let scoped = |scope, id: &str, reply: &str| Scoped {
            scope,
            rule: Rule {
                reply: reply.into(),
                ..rule(id)
            },
        };
        let rules = [
            scoped(Scope::User, "a", "mine"),
            scoped(Scope::Repository, "a", "theirs"),
            scoped(Scope::Repository, "b", "theirs"),
        ];
        let replies: Vec<_> = effective(&rules).iter().map(|r| r.reply.as_str()).collect();
        assert_eq!(replies, ["mine", "theirs"]);
        assert_eq!(Scope::User.as_str(), "user");
        assert_eq!(Scope::Repository.as_str(), "repository");
    }

    #[test]
    fn adds_and_removes_rules() {
        let dir = TempDir::new().unwrap();
        let files = Files {
            user: Some(dir.path().join("cfg/rules.toml")),
            repo: Some(dir.path().join("repo")),
        };
        assert_eq!(files.load().unwrap(), []);
        files.add(Scope::User, rule("a")).unwrap();
        files.add(Scope::Repository, rule("a")).unwrap();
        let err = files.add(Scope::User, rule("a")).unwrap_err();
        assert_eq!(err.to_string(), "there is a user rule a already");
        let scopes: Vec<_> = files.load().unwrap().iter().map(|s| s.scope).collect();
        assert_eq!(scopes, [Scope::User, Scope::Repository]);
        assert_eq!(files.remove(Scope::User, "a").unwrap(), rule("a"));
        let err = files.remove(Scope::User, "a").unwrap_err();
        assert_eq!(err.to_string(), "there is no user rule a");
        assert_eq!(files.load().unwrap().len(), 1);

        let none = Files::default();
        assert_eq!(none.load().unwrap(), []);
        let err = |r: Result<PathBuf>| r.unwrap_err().to_string();
        assert_eq!(
            err(none.path(Scope::User)),
            "can't find the configuration directory"
        );
        assert_eq!(err(none.path(Scope::Repository)), "not in a git repository");
    }

    #[cfg(unix)]
    #[test]
    fn reports_files_it_cant_write() {
        // A link into a missing folder reads as no file but can't be
        // written, even by root, who may write into any folder.
        use std::os::unix::fs::symlink;
        let dir = TempDir::new().unwrap();
        let file = dir.path().join("rules.toml");
        symlink(dir.path().join("missing/rules.toml"), &file).unwrap();
        let files = Files {
            user: Some(file),
            repo: None,
        };
        let err = files.add(Scope::User, rule("b")).unwrap_err();
        assert!(format!("{err:#}").starts_with("can't write "), "{err:#}");
    }

    #[cfg(unix)]
    #[test]
    fn writes_no_rules_through_links() {
        use std::os::unix::fs::symlink;
        let dir = TempDir::new().unwrap();
        let outside = dir.path().join("outside");
        fs::create_dir(&outside).unwrap();
        let linked = dir.path().join("linked");
        fs::create_dir(&linked).unwrap();
        symlink(&outside, linked.join(".github")).unwrap();
        let file = dir.path().join("file");
        fs::create_dir_all(file.join(".github")).unwrap();
        symlink(outside.join("rules.toml"), file.join(REPO_FILE)).unwrap();
        for root in [linked, file] {
            let files = Files {
                user: None,
                repo: Some(root),
            };
            let err = files.add(Scope::Repository, rule("b")).unwrap_err();
            assert!(format!("{err:#}").ends_with(": can't be a link"), "{err:#}");
        }
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    }

    #[test]
    fn refuses_invalid_rules() {
        for (rule, message) in [
            (rule("-a"), "invalid rule ID \"-a\""),
            (rule(""), "invalid rule ID \"\""),
            (rule("a b"), "invalid rule ID \"a b\""),
            (
                Rule {
                    description: " ".into(),
                    ..rule("a")
                },
                "the rule a has no description",
            ),
            (
                Rule {
                    reply: String::new(),
                    ..rule("a")
                },
                "the rule a has no reply",
            ),
        ] {
            let err = validate(&rule).unwrap_err().to_string();
            assert!(err.starts_with(message), "{err}");
        }
        assert!(validate(&rule("A.b_c-1")).is_ok());

        let dir = TempDir::new().unwrap();
        let path = dir.path().join("rules.toml");
        let files = Files {
            user: Some(path.clone()),
            repo: None,
        };
        let twice = "[[rule]]\nid = \"a\"\ndescription = \"d\"\nreply = \"r\"\n";
        for (text, message) in [
            (twice.repeat(2), "the rule a is there twice"),
            ("[[rule]]\nid = \"a\"\n".to_owned(), "missing field"),
            ("rules = []".to_owned(), "unknown field"),
            (
                "[[rule]]\nid = \"\"\ndescription = \"d\"\nreply = \"r\"\n".to_owned(),
                "invalid rule ID",
            ),
        ] {
            fs::write(&path, text).unwrap();
            let err = format!("{:#}", files.load().unwrap_err());
            assert!(err.starts_with("invalid rules in "), "{err}");
            assert!(err.contains(message), "{err}");
        }
    }
}
