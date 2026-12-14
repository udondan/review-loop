//! Configuration, merged from layers that override each other key by key:
//!
//! 1. the built-in defaults,
//! 2. the user configuration (`config.toml` in the platform's configuration
//!    directory, or the file given with `--config`),
//! 3. the repository configuration `.github/review-loop.toml` of the
//!    repository the command runs in. It may only set `bots` and `replies`,
//!    and not how bots are asked for a review: a cloned repository must not
//!    decide which commands `rlp` runs or what and where it writes.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use toml::{Table, Value};

use crate::bots::{self, BotSpec};
use crate::forge::MergeMethod;
use crate::replies::Replies;
use crate::rules::{self, Scoped};

const DEFAULTS: &str = include_str!("defaults.toml");

/// The path of the repository configuration, relative to the repository root.
pub const REPO_FILE: &str = ".github/review-loop.toml";

/// The keys the repository configuration may set.
const REPO_KEYS: &[&str] = &["bots", "replies"];

/// The keys the repository configuration of the base branch may set for
/// `rlp gate`. Only people who can push to the base branch change it, so it
/// may also decide which bots count and whether a pull request is ready.
const BASE_KEYS: &[&str] = &["bots", "replies", "ready"];

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub store: StoreConfig,
    pub forge: ForgeConfig,
    pub llm: LlmConfig,
    pub replies: Replies,
    pub watch: WatchConfig,
    pub ready: ReadyConfig,
    pub merge: MergeConfig,
    pub bots: BTreeMap<String, BotSpec>,
    /// The rules, yours first; see [`crate::rules`].
    #[serde(skip)]
    pub rules: Vec<Scoped>,
    /// Where the rules are.
    #[serde(skip)]
    pub rule_files: rules::Files,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoreConfig {
    /// Where the records are kept. Default: see [`crate::store::default_dir`].
    pub dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForgeConfig {
    pub github: GitHubConfig,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitHubConfig {
    pub api_url: String,
    /// The command that prints a token, used when the environment has none.
    pub token_command: Vec<String>,
}

/// How `rlp watch` works.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WatchConfig {
    /// The seconds between two polls.
    pub interval_secs: u64,
    /// Whether to ask the bots for a review of each head.
    pub request: bool,
}

/// How `rlp merge` works.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MergeConfig {
    pub method: MergeChoice,
}

/// The merge method to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeChoice {
    /// The first method the repository allows, of [`MergeMethod::ALL`].
    Auto,
    Squash,
    Merge,
    Rebase,
}

impl MergeChoice {
    /// The method chosen; `None` for `auto`.
    #[must_use]
    pub fn method(self) -> Option<MergeMethod> {
        match self {
            Self::Auto => None,
            Self::Squash => Some(MergeMethod::Squash),
            Self::Merge => Some(MergeMethod::Merge),
            Self::Rebase => Some(MergeMethod::Rebase),
        }
    }
}

impl std::str::FromStr for MergeChoice {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "auto" => Ok(Self::Auto),
            "squash" => Ok(Self::Squash),
            "merge" => Ok(Self::Merge),
            "rebase" => Ok(Self::Rebase),
            _ => Err(format!(
                "unknown merge method {text:?}: expected auto, squash, merge or rebase"
            )),
        }
    }
}

/// How `rlp ready` works.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadyConfig {
    /// The label that waives a bot for a pull request; `{bot}` is the name
    /// of the bot. Empty: labels waive no bot.
    pub waive_label: String,
}

impl ReadyConfig {
    /// Whether one of `labels` waives the bot `name`.
    #[must_use]
    pub fn waived_by_label(&self, labels: &[String], name: &str) -> bool {
        !self.waive_label.is_empty() && labels.contains(&self.waive_label.replace("{bot}", name))
    }
}

/// The language model that recognizes repeated findings by meaning.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LlmConfig {
    pub template: LlmTemplate,
    pub model: Option<String>,
    pub max_budget_usd: Option<f64>,
    pub timeout_secs: u64,
    pub command: Vec<String>,
    pub output_pointer: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LlmTemplate {
    /// No model: only findings with the same text are repeats.
    None,
    /// The Claude Code command line, `claude -p`.
    ClaudeCli,
    /// Any command, given in `command`.
    Command,
}

/// Where the user configuration comes from.
#[derive(Debug, Clone, Copy)]
pub enum UserFile<'a> {
    /// The default location; the file is optional.
    Default(Option<&'a Path>),
    /// A file given explicitly; it must exist.
    Explicit(&'a Path),
}

impl Config {
    /// Loads the configuration for a command that runs in `cwd`.
    pub fn load(user: UserFile<'_>, cwd: &Path) -> Result<Self> {
        let (user_path, mut table) = with_user(user)?;
        let root = repo_root(cwd);
        if let Some(root) = &root
            && let Some(repo) = read_in_repo(root, REPO_FILE)?
        {
            let path = root.join(REPO_FILE);
            only_keys(&repo, REPO_KEYS, &path.display().to_string())?;
            if let Some((bot, key)) = trusted(&repo) {
                bail!(
                    "{}: `bots.{}.{key}` can't be set in a repository: it decides what \
                     rlp writes to the pull request or whether it is ready",
                    path.display(),
                    bot.escape_debug()
                );
            }
            merge(&mut table, repo);
        }
        let mut config = Self::parse(table)?;
        config.rule_files = rules::Files {
            user: user_path.map(|p| p.with_file_name(rules::USER_FILE)),
            repo: root,
        };
        config.rules = config.rule_files.load()?;
        Ok(config)
    }

    /// Loads the configuration for `rlp gate`: the repository configuration
    /// comes from the base branch, `base` is its name and `text`, and it may
    /// set every key of a bot and `ready`. The gate needs no rules.
    pub fn load_for_gate(user: UserFile<'_>, base: Option<(&str, &str)>) -> Result<Self> {
        let (_, mut table) = with_user(user)?;
        if let Some((name, text)) = base {
            let origin = format!("{REPO_FILE} of {name}");
            let repo: Table = text
                .parse()
                .with_context(|| format!("can't parse {origin}"))?;
            only_keys(&repo, BASE_KEYS, &origin)?;
            merge(&mut table, repo);
        }
        Self::parse(table)
    }

    fn parse(table: Table) -> Result<Self> {
        Value::Table(table)
            .try_into()
            .context("invalid configuration")
    }
}

/// The built-in defaults with the user configuration, and its path.
fn with_user(user: UserFile<'_>) -> Result<(Option<&Path>, Table)> {
    let mut table = builtin();
    let (path, user) = match user {
        UserFile::Default(path) => (path, path.map(|p| read(p, false)).transpose()?.flatten()),
        UserFile::Explicit(path) => (Some(path), read(path, true)?),
    };
    if let Some(user) = user {
        merge(&mut table, user);
    }
    Ok((path, table))
}

/// Fails if the repository configuration from `origin` sets a key that is
/// not one of `allowed`.
fn only_keys(repo: &Table, allowed: &[&str], origin: &str) -> Result<()> {
    if let Some(key) = repo.keys().find(|k| !allowed.contains(&k.as_str())) {
        let (last, rest) = allowed.split_last().expect("allowed keys");
        bail!(
            "{origin}: `{}` can't be set in a repository; only {} and {last} can",
            key.escape_debug(),
            rest.join(", ")
        );
    }
    Ok(())
}

/// The keys of a bot that only you can set: who the bot is, how its results
/// look, whether `ready` waits for it and what `request` writes.
const TRUSTED_BOT_KEYS: [&str; 7] = [
    "enabled",
    "ids",
    "logins",
    "outcome",
    "ready",
    "request",
    "took_part",
];

/// The first bot and key of it that the configuration sets, of
/// [`TRUSTED_BOT_KEYS`].
fn trusted(config: &Table) -> Option<(&str, &str)> {
    let bots = config.get("bots").and_then(Value::as_table)?;
    bots.iter().find_map(|(name, bot)| {
        let bot = bot.as_table()?;
        TRUSTED_BOT_KEYS
            .into_iter()
            .find(|key| bot.contains_key(*key))
            .map(|key| (name.as_str(), key))
    })
}

fn builtin() -> Table {
    let mut table: Table = DEFAULTS.parse().expect("built-in defaults");
    let bots = bots::DEFAULTS
        .iter()
        .map(|(name, text)| {
            (
                (*name).to_owned(),
                Value::Table(text.parse().expect("built-in bot")),
            )
        })
        .collect();
    table.insert("bots".to_owned(), Value::Table(bots));
    table
}

/// Reads a configuration file. A missing file is `None` unless `required`.
/// The largest configuration file `rlp` reads. A repository can point its
/// file anywhere, for example at an endless device.
const MAX_SIZE: u64 = 1 << 20;

pub(crate) fn read(path: &Path, required: bool) -> Result<Option<Table>> {
    let text = match read_limited(path) {
        Err(e) if e.kind() == ErrorKind::NotFound && !required => return Ok(None),
        other => other.with_context(|| format!("can't read {}", path.display()))?,
    };
    let table = text
        .parse()
        .with_context(|| format!("can't parse {}", path.display()))?;
    Ok(Some(table))
}

/// Reads the file `file` of the repository at `root`. A repository can't
/// point it, or its folder, elsewhere through a link, so its content never
/// comes from outside the checkout.
pub(crate) fn read_in_repo(root: &Path, file: &str) -> Result<Option<Table>> {
    let path = root.join(file);
    let resolved = match path.canonicalize() {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        other => other.with_context(|| format!("can't read {}", path.display()))?,
    };
    if resolved != root.canonicalize()?.join(file) {
        bail!("{}: can't be a link", path.display());
    }
    read(&path, false)
}

fn read_limited(path: &Path) -> io::Result<String> {
    let mut text = String::new();
    File::open(path)?
        .take(MAX_SIZE + 1)
        .read_to_string(&mut text)?;
    if text.len() as u64 > MAX_SIZE {
        return Err(io::Error::other("larger than 1 MiB"));
    }
    Ok(text)
}

/// The repository configuration file of the repository that contains `cwd`.
fn repo_root(cwd: &Path) -> Option<PathBuf> {
    cwd.ancestors()
        .find(|dir| dir.join(".git").exists())
        .map(Path::to_path_buf)
}

/// Merges `over` into `base`: tables merge key by key, other values replace.
fn merge(base: &mut Table, over: Table) {
    for (key, value) in over {
        match (base.get_mut(&key), value) {
            (Some(Value::Table(base)), Value::Table(over)) => merge(base, over),
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;

    #[test]
    fn parses_merge_methods() {
        let methods = ["auto", "squash", "merge", "rebase"]
            .map(|text| text.parse::<MergeChoice>().unwrap().method());
        assert_eq!(
            methods,
            [
                None,
                Some(MergeMethod::Squash),
                Some(MergeMethod::Merge),
                Some(MergeMethod::Rebase)
            ]
        );
        assert!("octopus".parse::<MergeChoice>().is_err());
    }

    fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn defaults() {
        let dir = TempDir::new().unwrap();
        let config = Config::load(UserFile::Default(None), dir.path()).unwrap();
        assert!(config.store.dir.is_none());
        assert_eq!(config.forge.github.api_url, "https://api.github.com");
        assert_eq!(config.llm.template, LlmTemplate::None);
        assert_eq!(config.llm.timeout_secs, 300);
        assert!(config.llm.model.is_none() && config.llm.max_budget_usd.is_none());
        assert!(config.llm.command.is_empty() && config.llm.output_pointer.is_empty());
        assert_eq!(config.replies.rejected("no"), "no");
        assert_eq!(config.bots.len(), bots::DEFAULTS.len());
        let missing = dir.path().join("missing.toml");
        assert!(Config::load(UserFile::Default(Some(&missing)), dir.path()).is_ok());
    }

    #[test]
    fn layers_override_key_by_key() {
        let dir = TempDir::new().unwrap();
        let user = write(
            dir.path(),
            "user.toml",
            r#"
            store.dir = "/records"
            llm = { template = "claude-cli", model = "m", max_budget_usd = 0.5 }
            replies.fixed = "Done in {sha}."
            bots.codex.enabled = false
            bots.mine = { logins = ["my-reviewer[bot]"] }
            "#,
        );
        let repo = dir.path().join("repo");
        fs::create_dir_all(repo.join(".git")).unwrap();
        write(
            &repo,
            REPO_FILE,
            "replies.rejected = \"Won't fix: {reason}\"\n",
        );
        let cwd = repo.join("src/deep");
        fs::create_dir_all(&cwd).unwrap();

        let config = Config::load(UserFile::Default(Some(&user)), &cwd).unwrap();
        assert_eq!(config.store.dir.as_deref(), Some(Path::new("/records")));
        assert_eq!(config.llm.template, LlmTemplate::ClaudeCli);
        assert_eq!(config.llm.model.as_deref(), Some("m"));
        assert_eq!(config.llm.max_budget_usd, Some(0.5));
        assert_eq!(config.llm.timeout_secs, 300);
        assert_eq!(config.replies.fixed("abc", None), "Done in abc.");
        assert_eq!(config.replies.rejected("no"), "Won't fix: no");
        assert!(!config.bots["codex"].enabled);
        assert_eq!(
            config.bots["codex"].logins,
            ["chatgpt-codex-connector[bot]"]
        );
        assert!(config.bots["mine"].enabled);

        let explicit = Config::load(UserFile::Explicit(&user), dir.path()).unwrap();
        assert_eq!(explicit.llm.template, LlmTemplate::ClaudeCli);
    }

    #[test]
    fn the_base_branch_may_set_bots_and_ready() {
        let text = "ready.waive_label = \"skip:{bot}\"\n\
                    bots.codex.ids = [1]\n\
                    bots.codex.ready.clean_streak = 2\n";
        let config = Config::load_for_gate(UserFile::Default(None), Some(("main", text))).unwrap();
        assert_eq!(config.ready.waive_label, "skip:{bot}");
        assert_eq!(config.bots["codex"].ids, [1]);
        assert_eq!(config.bots["codex"].ready.clean_streak, 2);
        let plain = Config::load_for_gate(UserFile::Default(None), None).unwrap();
        assert_eq!(plain.bots["codex"].ids, [199_175_422]);

        let err =
            Config::load_for_gate(UserFile::Default(None), Some(("main", "llm.model = \"m\"")))
                .unwrap_err();
        assert!(
            format!("{err:#}").contains(
                ".github/review-loop.toml of main: `llm` can't be set in a repository; \
                 only bots, replies and ready can"
            ),
            "{err:#}"
        );
        let err = Config::load_for_gate(UserFile::Default(None), Some(("main", "["))).unwrap_err();
        assert!(format!("{err:#}").contains("can't parse .github/review-loop.toml of main"));
    }

    #[test]
    fn repository_may_only_set_bots_and_replies() {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join(".git")).unwrap();
        assert!(Config::load(UserFile::Default(None), dir.path()).is_ok());
        for key in ["llm.template = \"command\"", "store.dir = \"/tmp\""] {
            write(dir.path(), REPO_FILE, key);
            let err = Config::load(UserFile::Default(None), dir.path()).unwrap_err();
            assert!(
                format!("{err:#}")
                    .contains("can't be set in a repository; only bots and replies can"),
                "{err:#}"
            );
        }
        write(dir.path(), REPO_FILE, "\"a\\u001bb\" = 1");
        let err = Config::load(UserFile::Default(None), dir.path()).unwrap_err();
        assert!(format!("{err:#}").contains("`a\\u{1b}b`"), "{err:#}");
        // Bots that are no tables are refused as invalid, not as requests.
        for text in ["bots = 1", "bots.x = 1"] {
            write(dir.path(), REPO_FILE, text);
            let err = Config::load(UserFile::Default(None), dir.path()).unwrap_err();
            assert!(
                format!("{err:#}").contains("invalid configuration"),
                "{err:#}"
            );
        }
        write(
            dir.path(),
            REPO_FILE,
            "bots.codex.request = { mode = \"label\", label = \"automerge\" }",
        );
        let err = Config::load(UserFile::Default(None), dir.path()).unwrap_err();
        assert!(
            format!("{err:#}").contains("`bots.codex.request` can't be set in a repository"),
            "{err:#}"
        );
        for key in [
            "enabled = false",
            "logins = []",
            "outcome = []",
            "took_part = { body_regex = \"x\" }",
            "ready = {}",
        ] {
            write(dir.path(), REPO_FILE, &format!("bots.codex.{key}"));
            let err = Config::load(UserFile::Default(None), dir.path()).unwrap_err();
            assert!(
                format!("{err:#}").contains("can't be set in a repository"),
                "{err:#}"
            );
        }
        write(dir.path(), REPO_FILE, "bots.codex.split = []");
        let config = Config::load(UserFile::Default(None), dir.path()).unwrap();
        assert!(config.bots["codex"].split.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn repository_config_cant_be_a_link() {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join(".git")).unwrap();
        fs::create_dir(dir.path().join(".github")).unwrap();
        let secret = write(dir.path(), "secret.toml", "replies.fixed = \"x\"");
        std::os::unix::fs::symlink(&secret, dir.path().join(REPO_FILE)).unwrap();
        let err = Config::load(UserFile::Default(None), dir.path()).unwrap_err();
        assert!(format!("{err:#}").contains("can't be a link"), "{err:#}");
        fs::remove_dir_all(dir.path().join(".github")).unwrap();
        let outside = TempDir::new().unwrap();
        write(outside.path(), "review-loop.toml", "replies.fixed = \"x\"");
        std::os::unix::fs::symlink(outside.path(), dir.path().join(".github")).unwrap();
        let err = Config::load(UserFile::Default(None), dir.path()).unwrap_err();
        assert!(format!("{err:#}").contains("can't be a link"), "{err:#}");
    }

    #[test]
    fn reports_bad_files() {
        let dir = TempDir::new().unwrap();
        let missing = dir.path().join("missing.toml");
        let large = "#".repeat(1 << 20) + "#";
        let cases = [
            (
                UserFile::Explicit(&write(dir.path(), "big.toml", &large)),
                "larger than 1 MiB",
            ),
            (UserFile::Explicit(&missing), "can't read"),
            (
                UserFile::Explicit(&write(dir.path(), "a.toml", "x = ")),
                "can't parse",
            ),
            (
                UserFile::Explicit(&write(dir.path(), "b.toml", "colour = 1")),
                "unknown field",
            ),
            (
                UserFile::Explicit(&write(dir.path(), "c.toml", "llm.template = \"gpt\"")),
                "unknown variant",
            ),
            (
                UserFile::Explicit(&write(dir.path(), "d.toml", "bots.new.enabled = true")),
                "missing field `logins`",
            ),
        ];
        for (user, message) in cases {
            let err = format!("{:#}", Config::load(user, dir.path()).unwrap_err());
            assert!(err.contains(message), "{err}");
        }
    }
}
