//! What a game connected over its live link plays: its voices, parameters, states and
//! ducking, in a panel along the bottom; and the "Connect to Game" dialog.

use eframe::egui;
use file_format::live::LiveSnapshot;

use crate::live_client::LiveClient;
use crate::state::DawState;

/// The panel, while a game is connected; the connect dialog, while it is open.
pub fn show(state: &mut DawState, ui: &mut egui::Ui) {
    connect_dialog(state, ui.ctx());
    let Some(live) = &state.live else {
        return;
    };
    if !live.is_connected() {
        state.live = None;
        state.status_message = Some("The game closed its live link".to_string());
        return;
    }
    let snapshot = live.snapshot();
    let port = live.port;
    let mut disconnect = false;
    egui::Panel::bottom("game_panel")
        .resizable(true)
        .default_size(140.0)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.strong(format!("Game (port {port})"));
                if ui.button("Disconnect").clicked() {
                    disconnect = true;
                }
            });
            match &snapshot {
                None => {
                    ui.weak("Waiting for the game…");
                }
                Some(snapshot) => contents(ui, snapshot),
            }
        });
    if disconnect {
        state.live = None;
    }
}

/// The snapshot, in columns.
fn contents(ui: &mut egui::Ui, snapshot: &LiveSnapshot) {
    let seconds = |samples: u64| samples as f64 / snapshot.sample_rate.max(1) as f64;
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.strong("Playing");
            if snapshot.voices.is_empty() {
                ui.weak("nothing");
            }
            for voice in &snapshot.voices {
                let who = if voice.voice == 0 {
                    "music".to_string()
                } else {
                    format!("voice {}", voice.voice)
                };
                ui.label(format!(
                    "{who}: {} / {} at {:.2} s{}",
                    voice.bank,
                    voice.cue,
                    seconds(voice.playhead),
                    if voice.playing { "" } else { " (stopped)" }
                ));
            }
            if snapshot.ducked {
                ui.label("ducked");
            }
        });
        ui.separator();
        ui.vertical(|ui| {
            ui.strong("Parameters");
            for p in &snapshot.parameters {
                if p.now == p.value {
                    ui.label(format!("{}: {:.3}", p.name, p.value));
                } else {
                    ui.label(format!("{}: {:.3} (now {:.3})", p.name, p.value, p.now));
                }
            }
        });
        ui.separator();
        ui.vertical(|ui| {
            ui.strong("States");
            if snapshot.states.is_empty() {
                ui.weak("none set");
            }
            for (group, state) in &snapshot.states {
                ui.label(format!("{group}: {state}"));
            }
        });
    });
}

/// The dialog asking which port the game's live link listens on.
fn connect_dialog(state: &mut DawState, ctx: &egui::Context) {
    if !state.connect_open {
        return;
    }
    let mut open = true;
    let mut connect = false;
    egui::Window::new("Connect to Game")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            ui.label(
                "A game shares what it plays when it calls enable_live_link(port). Connect \
                 to it on this machine:",
            );
            ui.horizontal(|ui| {
                let label = ui.label("Port");
                ui.add(egui::DragValue::new(&mut state.live_port).range(1..=65535))
                    .labelled_by(label.id);
            });
            if ui.button("Connect").clicked() {
                connect = true;
            }
        });
    if connect {
        match LiveClient::connect(state.live_port) {
            Ok(client) => {
                state.live = Some(client);
                state.connect_open = false;
            }
            Err(e) => {
                state.status_message = Some(format!("No game on port {}: {e}", state.live_port));
            }
        }
    }
    if !open {
        state.connect_open = false;
    }
}

/// What the connected game's music is doing on the cue on show.
#[derive(Debug, Clone)]
pub struct GameView {
    /// Its playhead, at the editor's rate.
    pub playhead: u64,
    /// What its elements chose: element name, clip names.
    pub chosen: Vec<(String, Vec<String>)>,
}

/// The game's music, if it plays the cue named `bank` / `cue`: its playhead (at `rate`) and
/// what its elements chose, by element name.
pub fn game_on_cue(state: &DawState, bank: &str, cue: &str, rate: u32) -> Option<GameView> {
    let snapshot = state.live.as_ref()?.snapshot()?;
    let music = snapshot.voices.iter().find(|v| v.voice == 0)?;
    if music.bank != bank || music.cue != cue {
        return None;
    }
    let playhead =
        (music.playhead as u128 * rate as u128 / snapshot.sample_rate.max(1) as u128) as u64;
    let chosen = snapshot
        .elements
        .into_iter()
        .map(|e| (e.name, e.clips))
        .collect();
    Some(GameView { playhead, chosen })
}
