//! CLI contract from spec §2.6.

use std::process::Command;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_image-viewer"))
}

#[test]
fn help_and_version_exit_zero() {
    let help = bin().arg("--help").output().unwrap();
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("用法"));
    let version = bin().arg("--version").output().unwrap();
    assert!(version.status.success());
    assert!(String::from_utf8_lossy(&version.stdout).contains("image-viewer"));
}

#[test]
fn unknown_option_exits_two() {
    let output = bin().arg("--definitely-not-a-flag").output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("未知選項"));
}
