//! Command line parsing.

use std::ffi::OsString;

use clap::{CommandFactory, Parser};

/// Work through the findings of AI review bots on pull requests.
#[derive(Debug, Parser)]
#[command(name = "rlp", version, about)]
pub struct Cli {}

/// Parses `args` (with the program name first) and runs the command.
///
/// Returns the exit code: 0 on success, 2 for invalid arguments.
pub fn run<I, T>(args: I) -> u8
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    match Cli::try_parse_from(args) {
        Ok(_) => Cli::command().print_help().map_or(2, |()| 0),
        Err(err) => {
            let _ = err.print();
            u8::try_from(err.exit_code()).unwrap_or(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn exit_codes() {
        assert_eq!(run(["rlp"]), 0);
        assert_eq!(run(["rlp", "--version"]), 0);
        assert_eq!(run(["rlp", "--unknown"]), 2);
    }
}
