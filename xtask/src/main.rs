//! `cargo xtask verify [--strict]`: runs every automated gate, prints one line
//! per check and writes `target/verify/report.json`.

mod boundaries;

use std::fmt::Write as _;
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Pass,
    Fail,
    NotRun,
}

impl Status {
    fn label(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Fail => "FAIL",
            Self::NotRun => "NOT_RUN",
        }
    }
}

struct Check {
    name: &'static str,
    status: Status,
    detail: String,
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let strict = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["verify"] => false,
        ["verify", "--strict"] => true,
        _ => {
            eprintln!("usage: cargo xtask verify [--strict]\n\n--strict also fails on NOT_RUN.");
            return ExitCode::from(2);
        }
    };
    let Some(root) = Path::new(env!("CARGO_MANIFEST_DIR")).parent() else {
        return ExitCode::FAILURE;
    };

    let checks = [
        cargo(root, "format", "fmt --all -- --check"),
        boundary_check(root),
        cargo(
            root,
            "lint",
            "clippy --workspace --all-targets --locked -- -D warnings",
        ),
        cargo(root, "test", "test --workspace --locked"),
        cargo(root, "release-build", "build --release --locked"),
        cargo(
            root,
            "arm64-typecheck",
            "check --locked --target aarch64-unknown-linux-gnu",
        ),
        cargo(
            root,
            "x86-64-typecheck",
            "check --locked --target x86_64-unknown-linux-gnu",
        ),
        cargo(
            root,
            "windows-typecheck",
            "check --locked --target x86_64-pc-windows-msvc",
        ),
        cargo(
            root,
            "macos-typecheck",
            "check --locked --target aarch64-apple-darwin",
        ),
        audit(root),
    ];

    println!();
    for check in &checks {
        println!(
            "{:<8} {:<16} {}",
            check.status.label(),
            check.name,
            check.detail
        );
    }
    if let Err(error) = write_report(root, &checks) {
        eprintln!("could not write report: {error}");
        return ExitCode::FAILURE;
    }
    let failed = checks
        .iter()
        .any(|c| c.status == Status::Fail || (strict && c.status == Status::NotRun));
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn cargo(root: &Path, name: &'static str, arguments: &str) -> Check {
    println!("\n== {name}: cargo {arguments}");
    let status = Command::new(env!("CARGO"))
        .args(arguments.split(' '))
        .current_dir(root)
        .status();
    Check {
        name,
        status: match &status {
            Ok(status) if status.success() => Status::Pass,
            _ => Status::Fail,
        },
        detail: format!("cargo {arguments}"),
    }
}

fn boundary_check(root: &Path) -> Check {
    println!("\n== boundaries");
    let (status, detail) = match boundaries::violations(&root.join("src")) {
        Ok(found) if found.is_empty() => (Status::Pass, "module dependency rules".into()),
        Ok(found) => (Status::Fail, found.join("; ")),
        Err(error) => (Status::Fail, error.to_string()),
    };
    Check {
        name: "boundaries",
        status,
        detail,
    }
}

fn audit(root: &Path) -> Check {
    let installed = Command::new("cargo-deny")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if installed {
        cargo(root, "dependency-audit", "deny --locked check")
    } else {
        Check {
            name: "dependency-audit",
            status: Status::NotRun,
            detail: "cargo-deny is not installed".into(),
        }
    }
}

fn write_report(root: &Path, checks: &[Check]) -> std::io::Result<()> {
    let mut json = String::from("[\n");
    for (index, check) in checks.iter().enumerate() {
        let comma = if index + 1 == checks.len() { "" } else { "," };
        let _ = writeln!(
            json,
            r#"  {{"check":"{}","status":"{}","detail":"{}"}}{comma}"#,
            check.name,
            check.status.label(),
            escape(&check.detail),
        );
    }
    json.push_str("]\n");
    let directory = root.join("target/verify");
    std::fs::create_dir_all(&directory)?;
    std::fs::write(directory.join("report.json"), json)
}

fn escape(text: &str) -> String {
    text.chars()
        .flat_map(|c| match c {
            '"' | '\\' => vec!['\\', c],
            c if c.is_control() => vec![' '],
            c => vec![c],
        })
        .collect()
}
