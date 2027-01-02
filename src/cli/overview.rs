//! `rlp overview`: runs [`crate::overview`] on stdin and stdout.

use std::io::Write;
use std::path::PathBuf;
use std::rc::Rc;

use anyhow::Result;
use clap::{Args, Parser};
use directories::BaseDirs;
use tokio::io::{AsyncBufRead, BufReader};

use super::{Cli, Env, NotReady};
use crate::cmux;
use crate::overview::{self, Options, Output, Rlp, Tools};
use crate::store::Store;

/// The arguments of `overview`.
#[derive(Debug, Args)]
pub struct OverviewArgs {
    /// The file that keeps what the user chose in the window for the next
    /// start. Without one, that is forgotten.
    #[arg(long, value_name = "FILE")]
    pub memory: Option<PathBuf>,
    /// Serve the page to the Dock of this window of cmux instead, as `rlp
    /// open` starts it.
    #[arg(long, value_name = "WINDOW", conflicts_with = "memory")]
    pub cmux: Option<String>,
}

/// Runs the commands of the overview in this process, each as if it were
/// started in the directory given.
fn rlp(config: Option<PathBuf>, env: Env) -> Rlp {
    Rc::new(move |args, cwd| {
        let env = Env {
            cwd,
            // It only shows the pull requests: no session works on them.
            session: None,
            ..env.clone()
        };
        let config = config.clone();
        Box::pin(async move {
            let all = std::iter::once("rlp".to_owned()).chain(args);
            let mut out = Vec::new();
            let result = match Cli::try_parse_from(all) {
                Ok(cli) => super::execute(&Cli { config, ..cli }, &env, &mut out).await,
                Err(error) => Err(error.into()),
            };
            let (code, stderr) = match result {
                Ok(()) => (0, String::new()),
                Err(error) if error.is::<NotReady>() => (1, String::new()),
                Err(error) => (2, format!("rlp: {error:#}")),
            };
            Output {
                code: Some(code),
                stdout: String::from_utf8_lossy(&out).into_owned(),
                stderr,
            }
        })
    })
}

/// What the overview needs, as `cli` and `env` have it.
fn options(memory: Option<PathBuf>, (cli, env): (&Cli, &Env), store: &Store) -> Options {
    Options {
        tools: Tools {
            path: env.path.clone(),
            store: store.clone(),
            claude: BaseDirs::new().map(|dirs| dirs.home_dir().join(".claude")),
            rlp: rlp(cli.config.clone(), env.clone()),
        },
        cache: store.overview(),
        memory,
    }
}

/// Runs the overview of the lines of `input`.
pub async fn serve(
    args: &OverviewArgs,
    (cli, env): (&Cli, &Env),
    store: &Store,
    input: impl AsyncBufRead + Unpin,
    out: &mut (dyn Write + Send),
) -> Result<()> {
    let options = options(args.memory.clone(), (cli, env), store);
    overview::run(options, input, out).await
}

pub(super) async fn execute(
    args: &OverviewArgs,
    (cli, env): (&Cli, &Env),
    store: &Store,
    out: &mut (dyn Write + Send),
) -> Result<()> {
    if let Some(window) = &args.cmux {
        let options = options(None, (cli, env), store);
        return cmux::serve::serve(window, options, store, cmux::serve::LOOK).await;
    }
    let input = BufReader::new(tokio::io::stdin());
    serve(args, (cli, env), store, input, out).await
}
