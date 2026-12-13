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
    println!(
        "\n==> [1/{total}] layers: the editor's opentone_core / opentone_ui / opentone_app split (see README)"
    );
    let broken = check_layers(&workspace_root());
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

/// Crates that draw or open windows, which `opentone_core` (`daw_core/`) must not depend on:
/// it is the editor without its window, for any host to draw.
const UI_CRATES: &[&str] = &[
    "egui",
    "eframe",
    "egui_extras",
    "egui_kittest",
    "winit",
    "rfd",
    "opentone_ui",
    "opentone_app",
];

/// Desktop-host crates that `opentone_ui` (`daw_ui/`) must not depend on: `opentone_ui` holds
/// pure embeddable `egui` panels, while `opentone_app` owns the desktop window, dialogs and
/// platform workarounds.
const DESKTOP_CRATES: &[&str] = &[
    "eframe",
    "winit",
    "rfd",
    "image",
    "x11rb",
    "windows-sys",
    "objc2",
    "objc2-foundation",
    "objc2-app-kit",
    "opentone_app",
];

/// What the editor's crates under the workspace `root` do against their rules:
/// - `opentone_core` (`daw_core/`) depends on none of [`UI_CRATES`] (so the compiler keeps egui out of its code),
/// - `opentone_ui` (`daw_ui/`) depends on none of [`DESKTOP_CRATES`] (so any egui host can embed its panels),
/// - nothing in `opentone_ui`'s `ui/` builds an engine message, joins undo steps
///   (`opentone_core::handlers` does), or opens system dialogs directly (the host supplies
///   `FileDialogs`).
///
/// One line per offence, as `path:line: why`.
fn check_layers(root: &Path) -> Vec<String> {
    let mut broken = Vec::new();
    match fs::read_to_string(root.join("daw_core/Cargo.toml")) {
        Ok(manifest) => {
            for (line, why) in manifest_offences(
                &manifest,
                UI_CRATES,
                "opentone_core depends on a UI crate; draw in opentone_ui, or ask the host",
            ) {
                broken.push(format!("daw_core/Cargo.toml:{line}: {why}"));
            }
        }
        Err(e) => broken.push(format!("daw_core/Cargo.toml: could not read ({e})")),
    }
    match fs::read_to_string(root.join("daw_ui/Cargo.toml")) {
        Ok(manifest) => {
            for (line, why) in manifest_offences(
                &manifest,
                DESKTOP_CRATES,
                "opentone_ui depends on a desktop-host crate; keep windowing and dialogs in opentone_app",
            ) {
                broken.push(format!("daw_ui/Cargo.toml:{line}: {why}"));
            }
        }
        Err(e) => broken.push(format!("daw_ui/Cargo.toml: could not read ({e})")),
    }
    let ui = root.join("daw_ui/src/ui");
    let mut files = Vec::new();
    rust_files(&ui, &mut files);
    files.sort();
    if files.is_empty() {
        broken.push("daw_ui/src/ui: no Rust files found".to_string());
    }
    for path in files {
        let relative = path.strip_prefix(&ui).unwrap_or(&path);
        match fs::read_to_string(&path) {
            Ok(text) => {
                for (line, why) in ui_offences(&text) {
                    broken.push(format!(
                        "daw_ui/src/ui/{}:{line}: {why}",
                        relative.display()
                    ));
                }
            }
            Err(e) => broken.push(format!(
                "daw_ui/src/ui/{}: could not read ({e})",
                relative.display()
            )),
        }
    }
    broken
}

/// The lines of a `Cargo.toml` (1-based) that name a crate of `forbidden` as a dependency,
/// and why. Comments do not count.
fn manifest_offences(
    text: &str,
    forbidden: &[&str],
    why: &'static str,
) -> Vec<(usize, &'static str)> {
    let mut found = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let code = line.split('#').next().unwrap_or("");
        let Some((name, _)) = code.split_once('=') else {
            continue;
        };
        let name = name.split('.').next().unwrap_or("").trim();
        if forbidden.contains(&name) {
            found.push((i + 1, why));
        }
    }
    found
}

/// The offending lines of one `ui/` file's `text` (1-based) and why. Comments do not count.
fn ui_offences(text: &str) -> Vec<(usize, &'static str)> {
    let mut found = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let code = line.split("//").next().unwrap_or("");
        if code.contains("EngineMessage") {
            found.push((
                i + 1,
                "ui/ builds an EngineMessage; make the edit in opentone_core::handlers",
            ));
        }
        if code.contains("continue_undo_step") {
            found.push((
                i + 1,
                "ui/ joins undo steps; do it in opentone_core::handlers",
            ));
        }
        if code.contains("rfd::") || code.contains("SystemDialogs") {
            found.push((
                i + 1,
                "ui/ opens a system dialog directly; ask through opentone_core::dialogs::FileDialogs",
            ));
        }
        if code.contains("ViewportCommand") {
            found.push((
                i + 1,
                "ui/ sends a ViewportCommand; return host actions to app/host instead",
            ));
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
    fn the_layer_rules_skip_comments() {
        let ui = "use opentone_runtime::EngineMessage;\n\
                  // EngineMessage in a comment\n\
                  engine.continue_undo_step();\n\
                  // rfd::FileDialog in a comment\n\
                  rfd::FileDialog::new();\n\
                  let _ = SystemDialogs;\n\
                  ctx.send_viewport_cmd(egui::ViewportCommand::Close);";
        let lines: Vec<usize> = ui_offences(ui).iter().map(|o| o.0).collect();
        assert_eq!(lines, [1, 3, 5, 6, 7]);
        let manifest = "[dependencies]\nopentone_runtime = { path = \"../runtime\" }\n# egui = \"0.37\"\negui = \"0.37\"\neframe.workspace = true";
        let lines: Vec<usize> = manifest_offences(manifest, UI_CRATES, "ui")
            .iter()
            .map(|o| o.0)
            .collect();
        assert_eq!(lines, [4, 5]);
        let ui_manifest = "[dependencies]\negui = \"0.37\"\neframe = \"0.37\"\nrfd = \"0.18\"";
        let lines: Vec<usize> = manifest_offences(ui_manifest, DESKTOP_CRATES, "desktop")
            .iter()
            .map(|o| o.0)
            .collect();
        assert_eq!(lines, [3, 4]);
    }

    #[test]
    fn missing_manifest_or_ui_fails_the_layer_check() {
        let missing = std::env::temp_dir().join(format!("opentone_missing_{}", std::process::id()));
        let broken = check_layers(&missing);
        assert!(
            broken.iter().any(|s| s.starts_with("daw_core/Cargo.toml:")),
            "missing daw_core manifest should fail: {broken:#?}"
        );
        assert!(
            broken.iter().any(|s| s.starts_with("daw_ui/Cargo.toml:")),
            "missing daw_ui manifest should fail: {broken:#?}"
        );
        assert!(
            broken.iter().any(|s| s.starts_with("daw_ui/src/ui:")),
            "missing ui dir should fail: {broken:#?}"
        );
    }

    #[test]
    fn the_editor_keeps_its_layers() {
        let broken = check_layers(&workspace_root());
        assert!(broken.is_empty(), "{broken:#?}");
    }
}
