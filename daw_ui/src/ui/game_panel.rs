//! What a game connected over its live link plays: its voices, parameters, states and
//! ducking, in a panel along the bottom; and the "Connect to Game" dialog.

use opentone_format::live::LiveSnapshot;

use opentone_core::live_client::LiveClient;
use opentone_core::state::DawState;

/// The panel, while a game is connected; the connect dialog, while it is open.
pub fn show(state: &mut DawState, ui: &mut egui::Ui) {
    show_connect_dialog(state, ui.ctx());
    if !poll_connection(state) {
        return;
    }
    egui::Panel::bottom("game_panel")
        .resizable(true)
        .default_size(140.0)
        .show(ui, |ui| {
            show_contents(state, ui);
        });
}

/// Draw the connected game snapshot into any host `Ui` (such as a dock tab or panel).
pub fn show_contents(state: &mut DawState, ui: &mut egui::Ui) {
    ui.push_id("game_panel", |ui| {
        if !poll_connection(state) {
            ui.weak("No game connected.");
            return;
        }
        let Some(live) = &state.live else {
            return;
        };
        let snapshot = live.snapshot();
        let port = live.port;
        let mut disconnect = false;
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
        if disconnect {
            state.live = None;
        }
    });
}

/// Show the "Connect to Game" window while `state.connect_open` is true.
pub fn show_connect_dialog(state: &mut DawState, ctx: &egui::Context) {
    connect_dialog(state, ctx);
}

/// Drop a closed live link (with a status message) and report whether one is still active.
fn poll_connection(state: &mut DawState) -> bool {
    let Some(live) = &state.live else {
        return false;
    };
    if !live.is_connected() {
        state.live = None;
        state.status_message = Some("The game closed its live link".to_string());
        return false;
    }
    true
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
