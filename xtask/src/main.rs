//! Project automation, run with `cargo xtask <command>` (see `.cargo/config.toml`).
//!
//! `cargo xtask ci` runs the same checks as the GitHub workflow, locally and on any OS.

use std::env;
use std::process::{Command, ExitCode};
use std::time::Instant;

/// One CI step: a name and the cargo arguments that run it.
struct Step {
    name: &'static str,
    args: &'static [&'static str],
}

const CI_STEPS: &[Step] = &[
    Step {
        name: "format",
        args: &["fmt", "--all", "--", "--check"],
    },
    Step {
        name: "clippy",
        args: &[
            "clippy",
            "--workspace",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ],
    },
    Step {
        name: "build",
        args: &["build", "--workspace", "--all-targets"],
    },
    Step {
        name: "test",
        args: &["test", "--workspace"],
    },
];

const USAGE: &str = "\
Usage: cargo xtask <command>

Commands:
  ci      Check formatting, run clippy (warnings are errors), build and test.
          Same checks as .github/workflows/ci.yml.
  fix     Apply rustfmt and clippy's automatic fixes.";

fn main() -> ExitCode {
    match env::args().nth(1).as_deref() {
        Some("ci") => ci(),
        Some("fix") => fix(),
        Some("-h" | "--help" | "help") => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        other => {
            if let Some(cmd) = other {
                eprintln!("Unknown command: {cmd}\n");
            }
            eprintln!("{USAGE}");
            ExitCode::FAILURE
        }
    }
}

/// The cargo that invoked us (respects rustup toolchain selection), or `cargo` from PATH.
fn cargo() -> Command {
    Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
}

fn run_cargo(args: &[&str]) -> bool {
    match cargo().args(args).status() {
        Ok(status) => status.success(),
        Err(e) => {
            eprintln!("could not run cargo: {e}");
            false
        }
    }
}

fn ci() -> ExitCode {
    let started = Instant::now();
    for (i, step) in CI_STEPS.iter().enumerate() {
        println!(
            "\n==> [{}/{}] {}: cargo {}",
            i + 1,
            CI_STEPS.len(),
            step.name,
            step.args.join(" ")
        );
        if !run_cargo(step.args) {
            eprintln!("\nCI failed at step '{}'.", step.name);
            if step.name == "format" || step.name == "clippy" {
                eprintln!("`cargo xtask fix` can fix most of these automatically.");
            }
            return ExitCode::FAILURE;
        }
    }
    println!(
        "\nCI passed ({} steps, {:.0?}).",
        CI_STEPS.len(),
        started.elapsed()
    );
    ExitCode::SUCCESS
}

fn fix() -> ExitCode {
    let steps: [&[&str]; 2] = [
        &[
            "clippy",
            "--fix",
            "--workspace",
            "--all-targets",
            "--allow-dirty",
            "--allow-staged",
        ],
        &["fmt", "--all"],
    ];
    for args in steps {
        println!("\n==> cargo {}", args.join(" "));
        if !run_cargo(args) {
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}
