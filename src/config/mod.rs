//! Configuration, merged from layers that override each other key by key:
//!
//! 1. the built-in defaults,
//! 2. the user configuration (`config.toml` in the platform's configuration
//!    directory, or the file given with `--config`),
//! 3. the repository configuration `.github/review-loop.toml` of the
//!    repository the command runs in. It may only set `bots`, `replies` and
//!    `ready`, and not how bots are asked for a review: a cloned repository
//!    must not decide which commands `rlp` runs or what and where it writes.
//!    What only `rlp gate` reads from it, `ready` and the keys of a bot that
//!    decide that, is left out.
//!
//! Which bots are active can also be chosen for one checkout; see
//! [`active`].

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use toml::{Table, Value};

use crate::bots::{self, BotSpec};
use crate::forge::{MergeMethod, Pull};
use crate::pr_ref::PrRef;
use crate::replies::Replies;
use crate::rules::{self, Scoped};

pub mod active;

const DEFAULTS: &str = include_str!("defaults.toml");

/// The path of the repository configuration, relative to the repository root.
pub const REPO_FILE: &str = ".github/review-loop.toml";

/// The keys the repository configuration may set. Only people who can push
/// to the base branch change it there, so `rlp gate` also reads which bots
/// count and whether a pull request is ready; other commands leave that out.
const BASE_KEYS: &[&str] = &["bots", "replies", "ready"];

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub store: StoreConfig,
    pub forge: ForgeConfig,
    pub llm: LlmConfig,
    pub replies: Replies,
    pub watch: WatchConfig,
    pub request: RequestConfig,
    pub fixed: FixedConfig,
    pub ready: ReadyConfig,
    pub merge: MergeConfig,
    pub bots: BTreeMap<String, BotSpec>,
    /// The rules, yours first; see [`crate::rules`].
    #[serde(skip)]
    pub rules: Vec<Scoped>,
    /// Where the rules are.
    #[serde(skip)]
    pub rule_files: rules::Files,
    /// Where the active bots are read from.
    #[serde(skip)]
    pub active_files: active::Files,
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
    /// The command that listens for the events of a pull request where
    /// GitHub enables its event subscriptions for gh only; none if empty.
    pub events_command: Vec<String>,
}

/// How `rlp watch` works.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WatchConfig {
    /// The seconds between two polls.
    pub interval_secs: u64,
    /// The seconds between two polls while at most one check or review is
    /// outstanding and nothing waits for the agent.
    pub settle_interval_secs: u64,
    /// Whether to ask the bots for a review of each head.
    pub request: bool,
    /// Whether to look again as soon as GitHub tells of a change.
    pub events: EventsChoice,
}

/// Whether `rlp watch` listens for the events of the pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventsChoice {
    /// Where they are available; otherwise it only polls, without a word.
    #[default]
    Auto,
    /// Like `auto`, but warns once when they are not available.
    On,
    /// Never: it only polls.
    Off,
}

/// How the bots are asked for a review.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestConfig {
    /// The seconds after which a bot that was asked with a comment and has
    /// no result for the head yet is asked again. 0: never again.
    pub retry_secs: u64,
}

/// How `rlp fixed` works.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixedConfig {
    /// The seconds to wait for a pushed commit to show up in the pull
    /// request. 0: no waiting.
    pub wait_secs: u64,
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
    /// The active bots: those `ready` waits for and `request` asks. Empty:
    /// the bots that took part, and those configured as required.
    pub bots: Vec<String>,
    /// The label that switches a bot on for a pull request; `{bot}` is the
    /// name of the bot. Empty: no label does that.
    pub on_label: String,
    /// The label that switches a bot off for a pull request: it is neither
    /// waited for nor asked. Empty: no label does that.
    pub off_label: String,
    /// The logins of authors whose pull requests wait for no bot.
    pub waive_authors: Vec<String>,
    /// The head branches whose pull requests wait for no bot; `*` matches
    /// any text. A pull request from a fork never matches.
    pub waive_branches: Vec<String>,
    /// Whether the repository brings a pull request that is behind its base
    /// up to date by itself, such as with a workflow or a merge queue. Not
    /// one from a fork, which it can't push to.
    pub updates_branches: bool,
}

impl ReadyConfig {
    /// The label that switches the bot `name` on (`on`) or off, if there is
    /// one.
    #[must_use]
    pub fn label(&self, name: &str, on: bool) -> Option<String> {
        let template = if on { &self.on_label } else { &self.off_label };
        (!template.is_empty()).then(|| template.replace("{bot}", name))
    }

    /// The bot `label` switches on (`true`) or off, by its name, whether or
    /// not such a bot exists.
    #[must_use]
    pub fn switch_of<'a>(&self, label: &'a str) -> Option<(&'a str, bool)> {
        [(&self.on_label, true), (&self.off_label, false)]
            .into_iter()
            .find_map(|(template, on)| {
                let (prefix, suffix) = template.split_once("{bot}")?;
                let name = label.strip_prefix(prefix)?.strip_suffix(suffix)?;
                (!name.is_empty()).then_some((name, on))
            })
    }

    /// Why `pull` waits for no bot: `author <login>` or `branch <name>`.
    #[must_use]
    pub fn waiver(&self, pull: &Pull) -> Option<String> {
        if let Some(author) = &pull.author
            && self
                .waive_authors
                .iter()
                .any(|a| a.eq_ignore_ascii_case(author))
        {
            return Some(format!("author {author}"));
        }
        (!pull.fork
            && self
                .waive_branches
                .iter()
                .any(|pattern| wildcard(pattern, &pull.branch)))
        .then(|| format!("branch {}", pull.branch))
    }
}

/// Whether `text` matches `pattern`, in which `*` matches any text.
fn wildcard(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = text.strip_prefix(first) else {
        return false;
    };
    let mut parts: Vec<&str> = parts.collect();
    let Some(last) = parts.pop() else {
        // No `*`: the whole text.
        return rest.is_empty();
    };
    for part in parts {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    rest.ends_with(last)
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
            only_keys(&repo, BASE_KEYS, &path.display().to_string())?;
            let repo = for_gate_only(repo, &table);
            merge(&mut table, repo);
        }
        let mut config = Self::parse(table)?;
        config.rule_files = rules::Files {
            user: user_path.map(|p| p.with_file_name(rules::USER_FILE)),
            repo: root,
        };
        config.rules = config.rule_files.load()?;
        config.active_files = active::Files {
            git_dir: config.rule_files.repo.as_deref().and_then(active::git_dir),
            user: user_path.map(Path::to_path_buf),
            loaded: None,
        };
        Ok(config)
    }

    /// Loads the configuration for `rlp gate`: the repository configuration
    /// comes from the base branch, `base` is its name and `text`, and it may
    /// set every key of a bot and `ready`. The gate needs no rules.
    pub fn load_for_gate(user: UserFile<'_>, base: Option<(&str, &str)>) -> Result<Self> {
        let (_, mut table) = with_user(user)?;
        // Without a list in the base branch, the one there comes from the user.
        let mut source = active::Source::User;
        if let Some((name, text)) = base {
            let origin = format!("{REPO_FILE} of {name}");
            let repo: Table = text
                .parse()
                .with_context(|| format!("can't parse {origin}"))?;
            only_keys(&repo, BASE_KEYS, &origin)?;
            if repo
                .get("ready")
                .and_then(Value::as_table)
                .is_some_and(|ready| ready.contains_key("bots"))
            {
                source = active::Source::Repo;
            }
            merge(&mut table, repo);
        }
        let mut config = Self::parse(table)?;
        config.active_files.loaded = Some(source);
        Ok(config)
    }

    /// The active bots for `pr`, read again from their files.
    pub fn active_bots(&self, pr: Option<&PrRef>) -> Result<active::Active> {
        self.active_files.active(&self.ready.bots, pr)
    }

    fn parse(table: Table) -> Result<Self> {
        if table
            .get("ready")
            .and_then(Value::as_table)
            .is_some_and(|ready| ready.contains_key("waive_label"))
        {
            bail!("ready.waive_label was renamed to ready.off_label");
        }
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
const TRUSTED_BOT_KEYS: [&str; 9] = [
    "checks",
    "enabled",
    "ids",
    "logins",
    "outcome",
    "ready",
    "request",
    "took_part",
    "working",
];

/// The repository configuration without what only `rlp gate` reads from
/// the base branch: `ready` and the [`TRUSTED_BOT_KEYS`] of each bot. Your
/// own configuration decides them, so a bot it doesn't know drops out.
fn for_gate_only(mut config: Table, own: &Table) -> Table {
    config.remove("ready");
    if let Some(Value::Table(bots)) = config.get_mut("bots") {
        let known = |name: &str| {
            own.get("bots")
                .and_then(Value::as_table)
                .is_some_and(|own| own.contains_key(name))
        };
        bots.retain(|name, _| known(name));
        for (_, bot) in bots.iter_mut() {
            if let Value::Table(bot) = bot {
                for key in TRUSTED_BOT_KEYS {
                    bot.remove(key);
                }
            }
        }
    }
    config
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
        let text = "ready.off_label = \"skip:{bot}\"\n\
                    bots.codex.ids = [1]\n\
                    bots.codex.ready.clean_streak = 2\n\
                    bots.codex.ready.max_reviews = 3\n";
        let config = Config::load_for_gate(UserFile::Default(None), Some(("main", text))).unwrap();
        assert_eq!(config.ready.off_label, "skip:{bot}");
        assert_eq!(config.bots["codex"].ids, [1]);
        assert_eq!(config.bots["codex"].ready.clean_streak, 2);
        assert_eq!(config.bots["codex"].ready.max_reviews, Some(3));
        assert_eq!(config.active_files.loaded, Some(active::Source::User));
        let plain = Config::load_for_gate(UserFile::Default(None), None).unwrap();
        assert_eq!(plain.bots["codex"].ids, [199_175_422]);
        let listed = Config::load_for_gate(
            UserFile::Default(None),
            Some(("main", "ready.bots = [\"codex\"]\n")),
        )
        .unwrap();
        assert_eq!(listed.active_files.loaded, Some(active::Source::Repo));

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
        let none = "bots.codex.ready.max_reviews = 0\n";
        let err = Config::load_for_gate(UserFile::Default(None), Some(("main", none))).unwrap_err();
        assert!(
            format!("{err:#}").contains("max_reviews must be at least 1"),
            "{err:#}"
        );
    }

    #[test]
    fn repository_may_only_set_bots_replies_and_ready() {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join(".git")).unwrap();
        assert!(Config::load(UserFile::Default(None), dir.path()).is_ok());
        for key in ["llm.template = \"command\"", "store.dir = \"/tmp\""] {
            write(dir.path(), REPO_FILE, key);
            let err = Config::load(UserFile::Default(None), dir.path()).unwrap_err();
            assert!(
                format!("{err:#}")
                    .contains("can't be set in a repository; only bots, replies and ready can"),
                "{err:#}"
            );
        }
        write(dir.path(), REPO_FILE, "\"a\\u001bb\" = 1");
        let err = Config::load(UserFile::Default(None), dir.path()).unwrap_err();
        assert!(format!("{err:#}").contains("`a\\u{1b}b`"), "{err:#}");
        // Bots that are no tables are refused as invalid, not as requests.
        for text in ["bots = 1", "bots.codex = 1"] {
            write(dir.path(), REPO_FILE, text);
            let err = Config::load(UserFile::Default(None), dir.path()).unwrap_err();
            assert!(
                format!("{err:#}").contains("invalid configuration"),
                "{err:#}"
            );
        }
    }

    #[test]
    fn labels_switch_bots_on_and_off() {
        let dir = TempDir::new().unwrap();
        let mut ready = Config::load(UserFile::Default(None), dir.path())
            .unwrap()
            .ready;
        assert_eq!(ready.label("codex", true).unwrap(), "rlp:codex:on");
        assert_eq!(ready.label("codex", false).unwrap(), "rlp:codex:off");
        assert_eq!(ready.switch_of("rlp:codex:on"), Some(("codex", true)));
        assert_eq!(ready.switch_of("rlp:codex:off"), Some(("codex", false)));
        for label in ["rlp::on", "rlp:codex", "bug", "rlp:codex:onx"] {
            assert_eq!(ready.switch_of(label), None, "{label}");
        }
        ready.on_label = String::new();
        ready.off_label = "fixed".to_owned();
        assert_eq!(ready.label("codex", true), None);
        assert_eq!(ready.switch_of("rlp:codex:on"), None);
        assert_eq!(ready.switch_of("fixed"), None);
    }

    #[test]
    fn the_waive_label_was_renamed() {
        let err = Config::load_for_gate(
            UserFile::Default(None),
            Some(("main", "ready.waive_label = \"x\"\n")),
        )
        .unwrap_err();
        assert_eq!(
            format!("{err:#}"),
            "ready.waive_label was renamed to ready.off_label"
        );
    }

    #[test]
    fn leaves_out_what_only_the_gate_reads() {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join(".git")).unwrap();
        write(
            dir.path(),
            REPO_FILE,
            "replies.rejected = \"No: {reason}\"\n\
             ready.off_label = \"skip:{bot}\"\n\
             ready.waive_authors = [\"renovate[bot]\"]\n\
             [bots.codex]\n\
             enabled = false\n\
             checks = [\"build\"]\n\
             ids = [1]\n\
             logins = []\n\
             outcome = []\n\
             took_part = { body_regex = \"x\" }\n\
             ready = { clean_streak = 3 }\n\
             request = { mode = \"label\", label = \"automerge\" }\n\
             split = []\n\
             [bots.mine]\n\
             logins = [\"mine[bot]\"]\n",
        );
        let config = Config::load(UserFile::Default(None), dir.path()).unwrap();
        let builtin = Config::load_for_gate(UserFile::Default(None), None).unwrap();
        assert_eq!(config.ready.off_label, "rlp:{bot}:off");
        assert_eq!(config.ready.waive_authors, Vec::<String>::new());
        let (codex, default) = (&config.bots["codex"], &builtin.bots["codex"]);
        assert!(codex.enabled);
        assert_eq!(codex.ids, default.ids);
        assert_eq!(codex.checks, default.checks);
        assert_eq!(codex.logins, default.logins);
        assert_eq!(codex.ready.clean_streak, default.ready.clean_streak);
        assert_eq!(codex.request, default.request);
        assert_eq!(
            format!("{:?}", codex.outcome),
            format!("{:?}", default.outcome)
        );
        assert_eq!(
            format!("{:?}", codex.took_part),
            format!("{:?}", default.took_part)
        );
        // Only the gate learns of a bot from the repository.
        assert!(!config.bots.contains_key("mine"));
        // What the gate doesn't decide still counts.
        assert!(codex.split.is_empty());
        assert_eq!(config.replies.rejected, "No: {reason}");
    }

    #[test]
    fn waives_by_author_or_branch() {
        let config = Config::load_for_gate(
            UserFile::Default(None),
            Some((
                "main",
                "ready.waive_authors = [\"Renovate[bot]\"]\n\
                 ready.waive_branches = [\"release-please--*\", \"exact\"]\n",
            )),
        )
        .unwrap();
        let pull = |author: Option<&str>, branch: &str, fork: bool| Pull {
            title: String::new(),
            head: "abc".into(),
            base: "main".into(),
            base_sha: String::new(),
            branch: branch.into(),
            fork,
            author: author.map(Into::into),
            labels: Vec::new(),
            reviewers: Vec::new(),
            open: true,
            conflict: false,
            url: None,
            merged: None,
        };
        let ready = &config.ready;
        assert_eq!(
            ready
                .waiver(&pull(Some("renovate[bot]"), "x", true))
                .as_deref(),
            Some("author renovate[bot]")
        );
        assert_eq!(
            ready
                .waiver(&pull(Some("a"), "release-please--branches--main", false))
                .as_deref(),
            Some("branch release-please--branches--main")
        );
        assert_eq!(
            ready.waiver(&pull(None, "exact", false)).as_deref(),
            Some("branch exact")
        );
        // A fork names its branches as it likes.
        assert_eq!(ready.waiver(&pull(None, "exact", true)), None);
        assert_eq!(ready.waiver(&pull(Some("a"), "exactly", false)), None);
        assert_eq!(ready.waiver(&pull(Some("renovate"), "main", false)), None);
    }

    #[test]
    fn wildcards() {
        for (pattern, text, expected) in [
            ("a", "a", true),
            ("a", "ab", false),
            ("a*", "abc", true),
            ("*c", "abc", true),
            ("*b*", "abc", true),
            ("a*c", "ac", true),
            ("a*b*c", "axbyc", true),
            ("a*b*c", "axyc", false),
            ("a*a", "a", false),
            ("b*", "abc", false),
            ("*", "", true),
        ] {
            assert_eq!(wildcard(pattern, text), expected, "{pattern} {text}");
        }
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
