//! Project automation, run with `cargo xtask <command>` (see `.cargo/config.toml`).
//!
//! `cargo xtask ci` runs the same checks as the GitHub workflow, locally and on any OS.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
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
  ci      Check the editor's layers, check formatting, run clippy (warnings are
          errors), build and test. Same checks as .github/workflows/ci.yml.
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
    let total = CI_STEPS.len() + 1;
    println!("\n==> [1/{total}] layers: the editor's ui/ and handlers/ split (see README)");
    let broken = check_layers(&workspace_root().join("daw/src"));
    if !broken.is_empty() {
        for line in &broken {
            eprintln!("{line}");
        }
        eprintln!("\nCI failed at step 'layers'.");
        return ExitCode::FAILURE;
    }
    for (i, step) in CI_STEPS.iter().enumerate() {
        println!(
            "\n==> [{}/{total}] {}: cargo {}",
            i + 2,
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
    println!("\nCI passed ({total} steps, {:.0?}).", started.elapsed());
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

/// The workspace this xtask belongs to.
fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask sits in the workspace")
        .to_path_buf()
}

/// Files outside `ui/` that may use egui and `ui/`: the app shell.
const EGUI_ALLOWED: &[&str] = &["main.rs", "app.rs", "platform.rs"];

/// What the editor's code under `src` (its `daw/src`) does against its rules: nothing in
/// `ui/` builds an engine message or joins undo steps, and nothing outside `ui/` but the
/// files in [`EGUI_ALLOWED`] uses egui or refers to `ui/`. One line per offence, as
/// `path:line: why`.
fn check_layers(src: &Path) -> Vec<String> {
    let mut files = Vec::new();
    rust_files(src, &mut files);
    files.sort();
    let mut broken = Vec::new();
    for path in files {
        let relative = path.strip_prefix(src).unwrap_or(&path);
        let in_ui = relative.starts_with("ui");
        let allowed = EGUI_ALLOWED.iter().any(|f| relative == Path::new(f));
        let text = fs::read_to_string(&path).unwrap_or_default();
        for (line, why) in layer_offences(&text, in_ui, allowed) {
            broken.push(format!("daw/src/{}:{line}: {why}", relative.display()));
        }
    }
    broken
}

/// The offending lines of one file's `text` (1-based) and why. Comments do not count.
fn layer_offences(text: &str, in_ui: bool, egui_allowed: bool) -> Vec<(usize, &'static str)> {
    let mut found = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let code = line.split("//").next().unwrap_or("");
        if in_ui {
            if code.contains("EngineMessage") {
                found.push((
                    i + 1,
                    "ui/ builds an EngineMessage; make the edit in handlers/",
                ));
            }
            if code.contains("continue_undo_step") {
                found.push((i + 1, "ui/ joins undo steps; do it in handlers/"));
            }
        } else if !egui_allowed {
            if code.contains("egui") {
                found.push((
                    i + 1,
                    "egui outside ui/; convert at the drawing edge (ui/geometry.rs)",
                ));
            }
            if code.contains("crate::ui") {
                found.push((
                    i + 1,
                    "state or a handler reaches into ui/; move what it uses out",
                ));
            }
        }
    }
    found
}

/// Every `.rs` file under `dir`, into `out`.
fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layer_rules_skip_comments_and_allowed_files() {
        let ui = "use runtime::EngineMessage;\n// EngineMessage in a comment\nengine.continue_undo_step();";
        let lines: Vec<usize> = layer_offences(ui, true, false)
            .iter()
            .map(|o| o.0)
            .collect();
        assert_eq!(lines, [1, 3]);
        assert!(layer_offences("use eframe::egui; // shell", false, true).is_empty());
        assert_eq!(layer_offences("let p: egui::Pos2;", false, false).len(), 1);
        assert!(layer_offences("//! egui's names", false, false).is_empty());
        assert_eq!(
            layer_offences("crate::ui::theme::theme()", false, false).len(),
            1
        );
        assert!(layer_offences("/// See [`crate::ui::x`].", false, false).is_empty());
    }

    #[test]
    fn the_editor_keeps_its_layers() {
        let broken = check_layers(&workspace_root().join("daw/src"));
        assert!(broken.is_empty(), "{broken:#?}");
    }
}
