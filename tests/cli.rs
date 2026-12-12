use assert_cmd::Command;
use predicates::str::contains;

fn rlp() -> Command {
    Command::cargo_bin("rlp").unwrap()
}

#[test]
fn version() {
    rlp()
        .arg("--version")
        .assert()
        .success()
        .stdout(contains(concat!("rlp ", env!("CARGO_PKG_VERSION"))));
}

#[test]
fn help_without_arguments() {
    rlp().assert().success().stdout(contains("Usage: rlp"));
}

#[test]
fn unknown_argument() {
    rlp().arg("--unknown").assert().code(2);
}
