//! Play a cue from a runtime export:
//!
//! ```sh
//! cargo run -p runtime --release --example play_export -- music.otex ["Bank name" "Cue name"]
//! ```
//!
//! Plays the named cue (or the export's first cue) until interrupted. Lines typed as
//! `name=value` set engine parameters, which conditional rules can read.

use std::io::BufRead;
use std::path::Path;

use opentone_runtime::{EngineMessage, UIEvent};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(path) = args.first() else {
        anyhow::bail!("usage: play_export <file.otex> [<bank name> <cue name>]");
    };
    let mut engine = opentone_runtime::start_audio_engine();
    let export = opentone_runtime::load_export(Path::new(path), &engine.loader())?;
    for warning in &export.warnings {
        eprintln!("warning: {warning}");
    }
    let cue = match (args.get(1), args.get(2)) {
        (Some(bank), Some(cue)) => Some(
            export
                .cue(bank, cue)
                .ok_or_else(|| anyhow::anyhow!("no cue '{cue}' in bank '{bank}'"))?,
        ),
        _ => export.first_cue,
    };
    let Some(cue) = cue else {
        anyhow::bail!("the export has no cues");
    };
    // A bank not loaded with the export (On demand or Background) is read once the session
    // is handed over; wait for it, so the cue does not start silent.
    let loaded = export.session.get_bank(cue.0).is_some_and(|b| b.is_loaded);
    engine.replace_session(export.session, Some(cue));
    let mut ready = loaded;
    if !ready {
        println!("Loading the cue's bank...");
    }
    while !ready {
        for event in engine.poll_events() {
            match event {
                UIEvent::BankLoaded(id) if id == cue.0 => ready = true,
                UIEvent::OutputUnavailable(reason) => eprintln!("no audio output: {reason}"),
                _ => {}
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    engine.send(EngineMessage::Play);
    println!("Playing. Type name=value to set a parameter, Ctrl+C to stop.");

    // Parameter lines arrive from a reader thread; the main loop keeps the engine serviced.
    let (lines_tx, lines_rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if lines_tx.send(line).is_err() {
                break;
            }
        }
    });
    loop {
        for event in engine.poll_events() {
            if let UIEvent::OutputUnavailable(reason) = event {
                eprintln!("no audio output: {reason}");
            }
        }
        while let Ok(line) = lines_rx.try_recv() {
            match line
                .split_once('=')
                .map(|(k, v)| (k.trim(), v.trim().parse()))
            {
                Some((name, Ok(value))) => engine.set_parameter(name, value),
                _ => eprintln!("expected name=value, e.g. tension=0.8"),
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}
