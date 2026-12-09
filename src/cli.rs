//! CLI surface (spec §2.6): one optional PATH, `--help`, `--version`.

use std::path::PathBuf;

pub const USAGE: &str =
    "用法：image-viewer [PATH]\n\nPATH 是檔案時開啟該檔，是目錄時掃描並開啟第一張影像。";

#[derive(Debug, PartialEq, Eq)]
pub enum CliAction {
    /// Open the GUI with at most one path.
    Run {
        path: Option<PathBuf>,
        warning: Option<String>,
    },
    Help,
    Version,
    /// Print usage to stderr and exit 2.
    UsageError(String),
}

pub fn parse<I: IntoIterator<Item = String>>(args: I) -> CliAction {
    let mut path: Option<PathBuf> = None;
    let mut warning = None;
    for arg in args {
        if arg == "--help" || arg == "-h" {
            return CliAction::Help;
        }
        if arg == "--version" || arg == "-V" {
            return CliAction::Version;
        }
        if arg.starts_with('-') && arg != "-" {
            return CliAction::UsageError(format!("未知選項：{arg}"));
        }
        if path.is_some() {
            warning = Some("一次只開一個檔案".to_owned());
            continue;
        }
        path = Some(PathBuf::from(arg));
    }
    CliAction::Run { path, warning }
}

pub fn cli_main() -> i32 {
    let action = parse(std::env::args().skip(1));
    match action {
        CliAction::Help => {
            println!("影像檢視器 v{}\n\n{USAGE}", env!("CARGO_PKG_VERSION"));
            0
        }
        CliAction::Version => {
            println!("image-viewer {}", env!("CARGO_PKG_VERSION"));
            0
        }
        CliAction::UsageError(message) => {
            eprintln!("{message}\n{USAGE}");
            2
        }
        CliAction::Run { path, warning } => {
            if let Some(warning) = warning {
                eprintln!("{warning}");
            }
            crate::app::run(path)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_str(args: &[&str]) -> CliAction {
        parse(args.iter().map(|s| (*s).to_owned()))
    }

    #[test]
    fn no_args_runs_empty() {
        assert_eq!(
            parse_str(&[]),
            CliAction::Run {
                path: None,
                warning: None
            }
        );
    }

    #[test]
    fn one_path_is_opened() {
        assert_eq!(
            parse_str(&["/tmp/a.jpg"]),
            CliAction::Run {
                path: Some(PathBuf::from("/tmp/a.jpg")),
                warning: None
            }
        );
    }

    #[test]
    fn extra_paths_keep_the_first_and_warn() {
        match parse_str(&["a.jpg", "b.jpg"]) {
            CliAction::Run { path, warning } => {
                assert_eq!(path, Some(PathBuf::from("a.jpg")));
                assert_eq!(warning.as_deref(), Some("一次只開一個檔案"));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn help_and_version_win() {
        assert_eq!(parse_str(&["--help"]), CliAction::Help);
        assert_eq!(parse_str(&["-h"]), CliAction::Help);
        assert_eq!(parse_str(&["--version"]), CliAction::Version);
        assert_eq!(parse_str(&["-V"]), CliAction::Version);
    }

    #[test]
    fn unknown_option_is_usage_error() {
        assert!(matches!(parse_str(&["--nope"]), CliAction::UsageError(_)));
    }
}
