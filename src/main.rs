use std::process::ExitCode;

fn main() -> ExitCode {
    ExitCode::from(review_loop::cli::run(std::env::args_os()))
}
