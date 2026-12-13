//! The editor's panels driven without a window: controls are found by their labels and
//! clicked, and the result is checked on the engine's session.

use std::sync::Arc;

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use opentone_core::dialogs::NoDialogs;
use opentone_core::handlers::selection::SelectionHandler;
use opentone_core::state::DawState;
use opentone_runtime::{
    AudioData, AudioEngineHandle, Clip, Element, ElementType, EngineMessage, LoadPriority,
    ParameterDef, create_engine,
};
use opentone_ui::app::draw_ui;
use serde_json::{Value, json};

const SR: u32 = 48_000;

struct App {
    state: DawState,
    engine: AudioEngineHandle,
    /// The audio side, rendered by hand where a test needs playback (see `render`).
    audio: opentone_runtime::AudioEngine,
}

fn clip(name: &str) -> Clip {
    let data = AudioData::new(name, format!("/audio/{name}"), SR, vec![vec![0.5; 4800]]).unwrap();
    Clip::new(Arc::new(data), 0)
}

/// The default session with one layer holding a Conditional element (id 0, clips "kick.wav"
/// and "snare.wav", ids 0 and 1) and a Crossfade element (id 1).
fn app() -> App {
    let (mut engine, audio) = create_engine(SR, 2);
    engine.send(EngineMessage::AddLayerToCue {
        bank_id: 0,
        cue_id: 0,
    });
    for (element_type, start) in [(ElementType::Conditional, 0), (ElementType::Crossfade, SR)] {
        engine.send(EngineMessage::AddElementToCue {
            bank_id: 0,
            cue_id: 0,
            layer_id: 0,
            element_type,
            name: format!("{element_type:?}"),
            start_time_samples: start as u64,
            duration_samples: SR as u64,
        });
    }
    for name in ["kick.wav", "snare.wav"] {
        engine.send(EngineMessage::AddClip {
            bank_id: 0,
            cue_id: 0,
            element_id: 0,
            clip: clip(name),
        });
    }
    App {
        state: DawState::new(SR),
        engine,
        audio,
    }
}

fn harness(app: App) -> Harness<'static, App> {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1600.0, 1000.0))
        .build_ui_state(
            |ui, app: &mut App| draw_ui(&mut app.state, &mut app.engine, &NoDialogs, ui),
            app,
        );
    harness.run_steps(3);
    harness
}

fn element(harness: &Harness<'_, App>, id: u64) -> Element {
    let bank = harness.state().engine.session().get_bank(0).unwrap();
    bank.get_cue(0)
        .unwrap()
        .layers
        .iter()
        .flat_map(|l| l.elements.iter())
        .find(|e| e.id == id)
        .cloned()
        .unwrap()
}

fn rules(harness: &Harness<'_, App>) -> Vec<Value> {
    element(harness, 0)
        .behavior_params
        .and_then(|p| p.get("rules").and_then(Value::as_array).cloned())
        .unwrap_or_default()
}

fn click(harness: &mut Harness<'_, App>, label: &str) {
    harness.get_by_label(label).click();
    harness.run_steps(3);
}

#[test]
fn every_panel_draws_for_every_kind_of_selection() {
    let mut harness = harness(app());
    for label in [
        "Banks",
        "Assets",
        "Inspector",
        "Undo",
        "Redo",
        "Save",
        "Save As",
    ] {
        harness.get_by_label(label);
    }
    harness
        .get_by_label("Select an element, a clip or a track (by its header) to edit its settings.");
    for element_id in [0, 1] {
        harness.state_mut().state.select_element(element_id);
        harness.run_steps(2);
    }
    harness.get_by_label("Element: Crossfade");
    harness.state_mut().state.select_clip(1);
    harness.run_steps(2);
    harness.get_by_label("Clip: snare.wav");
    harness.state_mut().state.select_layer(0);
    harness.run_steps(2);
    harness.get_by_label("Track: Layer 0");
}

#[test]
fn a_track_volume_follows_a_parameter_set_in_the_inspector() {
    let mut harness = harness(app());
    let curve = |harness: &Harness<'_, App>| {
        let bank = harness.state().engine.session().get_bank(0).unwrap();
        bank.get_cue(0).unwrap().layers[0].volume_curve.clone()
    };
    harness.state_mut().state.select_layer(0);
    harness.run_steps(2);
    click(&mut harness, "Volume follows a parameter");
    // With no parameter yet: "intensity", rising from silence to 0 dB across 0 to 1.
    assert_eq!(
        curve(&harness),
        Some(opentone_runtime::VolumeCurve::new(
            "intensity",
            [(0.0, f32::NEG_INFINITY), (1.0, 0.0)]
        ))
    );
    harness.get_by_label("At 0.000: silent");
    let session = harness.state().state.session.clone().unwrap();
    assert!(
        session
            .parameters
            .iter()
            .any(|p| p.name == "intensity" && p.is_read)
    );

    // Renamed; the points stay.
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "Parameter")
        .focus();
    harness.run_steps(2);
    press(&mut harness, Modifiers::COMMAND, Key::A);
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "Parameter")
        .type_text("tension");
    harness.run_steps(2);
    let renamed = curve(&harness).unwrap();
    assert_eq!(renamed.parameter, "tension");
    assert_eq!(renamed.points(), [(0.0, f32::NEG_INFINITY), (1.0, 0.0)]);

    // The value the music reads moves along the curve.
    harness.state_mut().engine.set_parameter("tension", 0.5);
    harness.run_steps(2);
    harness.get_by_label("At 0.500: -40.0 dB");

    click(&mut harness, "Volume follows a parameter");
    assert_eq!(curve(&harness), None);
}

#[test]
fn conditional_rules_are_edited_in_the_inspector() {
    let mut harness = harness(app());
    harness.state_mut().state.select_element(0);
    harness.run_steps(2);
    harness.get_by_label("Element: Conditional");
    assert!(rules(&harness).is_empty());

    click(&mut harness, "Add rule");
    click(&mut harness, "Add rule");
    let added = rules(&harness);
    assert_eq!(added.len(), 2);
    assert_eq!(added[0]["predicate"]["kind"], "Always");
    harness.get_by_label("Rule 2");

    // Remove the first rule (each rule has a remove button).
    harness
        .get_all_by_label("Remove rule")
        .next()
        .unwrap()
        .click();
    harness.run_steps(3);
    assert_eq!(rules(&harness).len(), 1);
    assert!(harness.query_by_label("Rule 2").is_none());
}

#[test]
fn every_kind_of_rule_is_shown_and_parameters_are_listed() {
    let mut harness = harness(app());
    let params = json!({
        "strategy": "Weighted",
        "default_clip": 1,
        "rules": [
            {"target_clip": 0, "weight": 2.0, "predicate": {"kind": "Always"}},
            {"target_clip": 1, "predicate": {"kind": "PlayheadRange", "start": 0, "end": 24000}},
            {"target_clip": 0, "predicate": {"kind": "LoopCountModulo", "modulo": 3, "equals": 1}},
            {"target_clip": 1, "predicate": {"kind": "RandomChance", "probability": 0.25}},
            {"target_clip": 5, "predicate":
                {"kind": "ExternalParamCmp", "key": "tension", "op": "Ge", "value": 0.5}}
        ]
    });
    harness
        .state_mut()
        .engine
        .send(EngineMessage::SetElementBehaviorParams {
            bank_id: 0,
            cue_id: 0,
            element_id: 0,
            params: Some(params),
        });
    harness.state_mut().state.select_element(0);
    harness.run_steps(3);
    harness.get_by_label("Rule 5");
    harness.get_by_label("Parameters");
    harness.get_by_label("tension");
    // Drawing the rules must not rewrite them.
    assert_eq!(rules(&harness).len(), 5);
    assert_eq!(rules(&harness)[4]["target_clip"], 5);
    let parameters = &harness.state().state.session.as_ref().unwrap().parameters;
    assert_eq!(parameters.len(), 1);
    assert_eq!(
        (parameters[0].name.as_str(), parameters[0].value),
        ("tension", 0.0)
    );
}

#[test]
fn the_crossfade_curve_is_chosen_in_the_inspector() {
    let mut harness = harness(app());
    harness.state_mut().state.select_element(1);
    harness.run_steps(2);
    assert_eq!(
        element(&harness, 1).crossfade_curve(),
        opentone_runtime::CrossfadeCurve::Linear
    );
    harness
        .get_by_role_and_label(egui::accesskit::Role::ComboBox, "Curve")
        .click();
    harness.run_steps(3);
    click(&mut harness, "Equal power");
    assert_eq!(
        element(&harness, 1).crossfade_curve(),
        opentone_runtime::CrossfadeCurve::EqualPower
    );
    assert_eq!(
        element(&harness, 1).behavior_params,
        Some(json!({"curve": "EqualPower"}))
    );
}

#[test]
fn a_conditional_switch_is_set_in_the_inspector() {
    let mut harness = harness(app());
    harness.state_mut().state.select_element(0);
    harness.run_steps(2);
    let switch = |harness: &Harness<'_, App>| element(harness, 0).conditional().map(|c| c.switch);
    harness
        .get_by_role_and_label(egui::accesskit::Role::ComboBox, "Parameter changes")
        .click();
    harness.run_steps(3);
    click(&mut harness, "at the next pass");
    type_number(&mut harness, "Switch fade", "50");
    harness
        .get_by_role_and_label(egui::accesskit::Role::ComboBox, "Switch curve")
        .click();
    harness.run_steps(3);
    click(&mut harness, "Linear");
    assert_eq!(
        switch(&harness),
        Some(opentone_runtime::element::ConditionalSwitch {
            fade_ms: 50,
            curve: opentone_runtime::CrossfadeCurve::Linear,
            at_next_pass: true,
        })
    );
    let params = element(&harness, 0).behavior_params.unwrap();
    assert_eq!(
        (
            &params["switch_on"],
            &params["switch_fade_ms"],
            &params["switch_curve"]
        ),
        (&json!("NextPass"), &json!(50), &json!("Linear"))
    );
}

#[test]
fn clip_gain_is_edited_in_the_inspector() {
    let mut harness = harness(app());
    harness.state_mut().state.select_clip(0);
    harness.run_steps(2);
    let gain = |harness: &Harness<'_, App>| element(harness, 0).clips[0].gain;
    assert_eq!(gain(&harness), 1.0);
    click(&mut harness, "Silent");
    assert_eq!(gain(&harness), 0.0);
    click(&mut harness, "Silent");
    assert_eq!(gain(&harness), 1.0);
}

/// Selecting something whose stored values lie just outside its field's range edits nothing:
/// a clip played to the end of its file (where the length's maximum, file end minus start,
/// rounds a hair below the length) and an element shorter than the shortest one the field
/// makes.
#[test]
fn selecting_out_of_range_values_leaves_a_saved_project_unchanged() {
    let mut harness = harness(app());
    let data = AudioData::new("long.wav", "/audio/long.wav", SR, vec![vec![0.5; 58_000]]).unwrap();
    let engine = &mut harness.state_mut().engine;
    engine.send(EngineMessage::AddClip {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
        clip: Clip::new(Arc::new(data), 0),
    });
    engine.send(EngineMessage::SetClipTrim {
        clip_id: 2,
        element_offset_samples: 0,
        source_offset_samples: 10_000,
        length_samples: 48_000,
    });
    engine.send(EngineMessage::AddElementToCue {
        bank_id: 0,
        cue_id: 0,
        layer_id: 0,
        element_type: ElementType::Sequential,
        name: "Blip".into(),
        start_time_samples: 5 * SR as u64,
        duration_samples: 240,
    });
    let dir = temp_dir("out_of_range");
    engine.send(EngineMessage::SaveProject {
        path: dir.join("song.rgxproj"),
    });
    harness.run_steps(2);
    assert_eq!(harness.state().state.window_title, "song.rgxproj - Regxis");

    harness.state_mut().state.select_clip(2);
    harness.run_steps(5);
    assert_eq!(harness.state().state.window_title, "song.rgxproj - Regxis");
    let clip = element(&harness, 0)
        .clips
        .into_iter()
        .find(|c| c.id == 2)
        .unwrap();
    assert_eq!(
        (clip.source_offset_samples(), clip.len_samples()),
        (10_000, 48_000)
    );

    harness.state_mut().state.select_element(2);
    harness.run_steps(5);
    assert_eq!(harness.state().state.window_title, "song.rgxproj - Regxis");
    assert_eq!(element(&harness, 2).duration_samples, 240);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn undo_and_redo_buttons_and_shortcuts_work() {
    let mut harness = harness(app());
    harness.state_mut().state.select_element(0);
    harness.run_steps(2);
    click(&mut harness, "Add rule");
    assert_eq!(rules(&harness).len(), 1);

    click(&mut harness, "Undo");
    assert!(rules(&harness).is_empty());
    click(&mut harness, "Redo");
    assert_eq!(rules(&harness).len(), 1);

    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    harness.run_steps(3);
    assert!(rules(&harness).is_empty(), "Ctrl+Z undoes");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Y);
    harness.run_steps(3);
    assert_eq!(rules(&harness).len(), 1, "Ctrl+Y redoes");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    harness.run_steps(3);
    harness.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    harness.run_steps(3);
    assert_eq!(rules(&harness).len(), 1, "Ctrl+Shift+Z redoes");
}

fn element_names(harness: &Harness<'_, App>) -> Vec<String> {
    let bank = harness.state().engine.session().get_bank(0).unwrap();
    let mut names: Vec<String> = bank.get_cue(0).unwrap().layers[0]
        .elements
        .iter()
        .map(|e| e.name.clone())
        .collect();
    names.sort();
    names
}

fn press(harness: &mut Harness<'_, App>, modifiers: Modifiers, key: Key) {
    harness.key_press_modifiers(modifiers, key);
    harness.run_steps(3);
}

#[test]
fn space_plays_and_pauses_and_home_or_enter_return_to_start() {
    let mut harness = harness(app());
    let playing = |harness: &Harness<'_, App>| harness.state().engine.is_playing();
    press(&mut harness, Modifiers::NONE, Key::Space);
    assert!(playing(&harness), "Space plays");
    press(&mut harness, Modifiers::NONE, Key::Space);
    assert!(!playing(&harness), "Space pauses");

    // A focused button would also click on Space; the shortcut takes the key first.
    harness.get_by_label("Play").focus();
    harness.run_steps(2);
    press(&mut harness, Modifiers::NONE, Key::Space);
    assert!(
        playing(&harness),
        "Space toggles once with the Play button focused"
    );
    press(&mut harness, Modifiers::NONE, Key::Space);

    for key in [Key::Home, Key::Enter] {
        harness.state_mut().state.playhead_position = 5 * SR as u64;
        press(&mut harness, Modifiers::NONE, key);
        assert_eq!(harness.state().state.playhead_position, 0, "{key:?}");
    }
}

#[test]
fn delete_and_backspace_remove_the_selection() {
    let mut harness = harness(app());
    harness.state_mut().state.select_clip(0);
    press(&mut harness, Modifiers::NONE, Key::Delete);
    let clips: Vec<String> = element(&harness, 0)
        .clips
        .iter()
        .map(|c| c.asset_id.clone())
        .collect();
    assert_eq!(clips, ["/audio/snare.wav"], "only the clip goes");
    assert_eq!(element_names(&harness).len(), 2);

    // Both multi-selected elements go with one Backspace.
    let state = &mut harness.state_mut().state;
    SelectionHandler::select_element_with_modifiers(state, 0, false);
    SelectionHandler::select_element_with_modifiers(state, 1, true);
    press(&mut harness, Modifiers::NONE, Key::Backspace);
    assert!(element_names(&harness).is_empty());
}

#[test]
fn ctrl_d_duplicates_the_selection_once_per_press() {
    let mut harness = harness(app());
    harness.state_mut().state.select_element(1);
    harness.run_steps(2);
    press(&mut harness, Modifiers::COMMAND, Key::D);
    assert_eq!(
        element_names(&harness),
        ["Conditional", "Crossfade", "Crossfade Copy"]
    );
    // Holding the keys: egui marks the key-downs after the first as repeats.
    for _ in 0..3 {
        harness.key_down_modifiers(Modifiers::COMMAND, Key::D);
        harness.run_steps(1);
    }
    harness.key_up_modifiers(Modifiers::COMMAND, Key::D);
    harness.run_steps(2);
    assert_eq!(element_names(&harness).len(), 4, "one more copy per press");
}

#[test]
fn editing_text_keeps_the_keys() {
    let mut harness = harness(app());
    harness.state_mut().state.select_element(0);
    harness.get_by_label("Default Cue").click_secondary();
    harness.run_steps(3);
    click(&mut harness, "Rename Cue");
    // The dialog's field, holding the cue's name (its text run matches too, after it).
    harness
        .get_all_by_value("Default Cue")
        .next()
        .unwrap()
        .focus();
    harness.run_steps(2);
    for key in [Key::Backspace, Key::Delete, Key::Space, Key::Home] {
        press(&mut harness, Modifiers::NONE, key);
    }
    assert_eq!(element_names(&harness).len(), 2, "nothing was deleted");
    assert!(
        !harness.state().engine.is_playing(),
        "nothing started playing"
    );
}

#[test]
fn cues_are_renamed_and_duplicated_from_their_menu() {
    let mut harness = harness(app());
    let cue_names = |harness: &Harness<'_, App>| -> Vec<String> {
        let bank = harness.state().engine.session().get_bank(0).unwrap();
        let mut cues: Vec<_> = bank.cues.values().collect();
        cues.sort_by_key(|c| c.id);
        cues.iter().map(|c| c.name.clone()).collect()
    };
    harness.get_by_label("Default Cue").click_secondary();
    harness.run_steps(3);
    click(&mut harness, "Duplicate Cue");
    assert_eq!(cue_names(&harness), ["Default Cue", "Default Cue Copy"]);

    harness.get_by_label("Default Cue Copy").click_secondary();
    harness.run_steps(3);
    click(&mut harness, "Rename Cue");
    harness.get_by_label("Rename Cue");
    harness.state_mut().state.bank_browser_state.rename_cue_name = "Battle".into();
    click(&mut harness, "Rename");
    assert_eq!(cue_names(&harness), ["Default Cue", "Battle"]);
    assert!(
        harness.query_by_label("Rename Cue").is_none(),
        "the dialog closed"
    );
    harness.get_by_label("Battle");
}

#[test]
fn only_banks_that_are_not_being_edited_can_be_unloaded() {
    let mut harness = harness(app());
    harness.state_mut().engine.send(EngineMessage::CreateBank {
        name: "Other".into(),
        load_priority: LoadPriority::OnDemand,
    });
    harness.run_steps(3);
    let loaded = |harness: &Harness<'_, App>, bank_id: u64| {
        harness.state().engine.session().is_bank_loaded(bank_id)
    };
    assert!(loaded(&harness, 0) && loaded(&harness, 1));
    // Both banks show an unload button; the one for the bank being edited is disabled.
    let buttons: Vec<_> = harness.get_all_by_label("Unload bank").collect();
    assert_eq!(buttons.len(), 2);
    for button in buttons {
        button.click();
    }
    harness.run_steps(3);
    assert!(loaded(&harness, 0), "the bank being edited stays loaded");
    assert!(!loaded(&harness, 1));
    harness.get_by_label("Unloaded");
    click(&mut harness, "Load bank");
    assert!(loaded(&harness, 1));
}

// ---------- Files (the parts behind the file dialogs) ----------

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("opentone_daw_ui_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Add a clip loaded from a real WAV file in `dir` to element 0.
fn add_file_clip(harness: &mut Harness<'_, App>, dir: &std::path::Path) {
    let wav = dir.join("tone.wav");
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: SR,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(&wav, spec).unwrap();
    for _ in 0..480 {
        writer.write_sample(8_000i16).unwrap();
    }
    writer.finalize().unwrap();
    let engine = &mut harness.state_mut().engine;
    let clip = engine.loader().clip(&wav.to_string_lossy(), 0).unwrap();
    engine.send(EngineMessage::AddClip {
        bank_id: 0,
        cue_id: 0,
        element_id: 1,
        clip,
    });
    harness.run_steps(2);
}

#[test]
fn save_and_ctrl_s_write_the_known_project_file() {
    let dir = temp_dir("save");
    let mut harness = harness(app());
    add_file_clip(&mut harness, &dir);
    let path = dir.join("song.rgxproj");
    // As after a first "Save As" or a load: the session knows its file.
    harness
        .state_mut()
        .engine
        .send(EngineMessage::SaveProject { path: path.clone() });
    harness.run_steps(2);
    click(&mut harness, "Save");
    assert!(path.exists(), "Save wrote the project file");

    // Ctrl+S does the same.
    std::fs::remove_file(&path).unwrap();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    harness.run_steps(3);
    assert!(path.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- Unsaved changes ----------

fn layer_count(harness: &Harness<'_, App>) -> usize {
    let bank = harness.state().engine.session().get_bank(0).unwrap();
    bank.get_cue(0).unwrap().layers.len()
}

/// Run frames, collecting the window commands they send.
fn run_collecting_commands(
    harness: &mut Harness<'_, App>,
    steps: usize,
) -> Vec<egui::ViewportCommand> {
    let mut commands = Vec::new();
    for _ in 0..steps {
        harness.run_steps(1);
        if let Some(viewport) = harness
            .output()
            .viewport_output
            .get(&egui::ViewportId::ROOT)
        {
            commands.extend(viewport.commands.iter().cloned());
        }
    }
    commands
}

#[test]
fn unsaved_changes_are_marked_in_the_title_and_status_bar() {
    let mut harness = harness(app());
    assert_eq!(harness.state().state.window_title, "Untitled* - Regxis");
    harness.get_by_label("Modified");

    let dir = temp_dir("marker");
    let path = dir.join("song.rgxproj");
    harness
        .state_mut()
        .engine
        .send(EngineMessage::SaveProject { path });
    harness.run_steps(2);
    assert_eq!(harness.state().state.window_title, "song.rgxproj - Regxis");
    assert!(harness.query_by_label("Modified").is_none());

    harness.state_mut().state.select_element(0);
    press(&mut harness, Modifiers::NONE, Key::Delete);
    assert_eq!(harness.state().state.window_title, "song.rgxproj* - Regxis");
    press(&mut harness, Modifiers::COMMAND, Key::Z);
    assert_eq!(
        harness.state().state.window_title,
        "song.rgxproj - Regxis",
        "undone back to what was saved"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn new_project_asks_before_discarding_changes() {
    let mut harness = harness(app());
    click(&mut harness, "New Project");
    harness.get_by_label("Save changes to Untitled before starting a new project?");
    press(&mut harness, Modifiers::NONE, Key::Delete);
    assert_eq!(
        element_names(&harness).len(),
        2,
        "shortcuts wait for the answer"
    );
    click(&mut harness, "Cancel");
    assert!(harness.query_by_label("Unsaved changes").is_none());
    assert_eq!(layer_count(&harness), 1, "cancel keeps the session");

    click(&mut harness, "New Project");
    click(&mut harness, "Don't Save");
    assert_eq!(layer_count(&harness), 0, "a new, empty project");
    assert!(!harness.state().engine.is_modified());

    // Nothing to lose: no question.
    click(&mut harness, "New Project");
    assert!(harness.query_by_label("Unsaved changes").is_none());
}

#[test]
fn save_in_the_prompt_saves_then_goes_on() {
    let dir = temp_dir("prompt_save");
    let mut harness = harness(app());
    add_file_clip(&mut harness, &dir);
    let path = dir.join("song.rgxproj");
    harness
        .state_mut()
        .engine
        .send(EngineMessage::SaveProject { path: path.clone() });
    harness.state_mut().state.select_element(0);
    harness.run_steps(2);
    press(&mut harness, Modifiers::NONE, Key::Delete);

    click(&mut harness, "New Project");
    harness.get_by_label("Save changes to song.rgxproj before starting a new project?");
    // The prompt's button, not the status bar's: the prompt is built last.
    harness.get_all_by_label("Save").last().unwrap().click();
    harness.run_steps(3);
    let saved = std::fs::File::open(&path).expect("the project was saved");
    let project = opentone_format::project::load::load_project_from_reader(saved).unwrap();
    assert_eq!(
        project.session.banks[0].cues[0].layers[0].elements.len(),
        1,
        "with the deletion"
    );
    assert_eq!(layer_count(&harness), 0, "then the new project started");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn closing_the_window_asks_before_discarding_changes() {
    let mut harness = harness(app());
    let request_close = |harness: &mut Harness<'_, App>| {
        harness
            .input_mut()
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .events
            .push(egui::ViewportEvent::Close);
    };
    request_close(&mut harness);
    let commands = run_collecting_commands(&mut harness, 2);
    assert!(commands.contains(&egui::ViewportCommand::CancelClose));
    harness.get_by_label("Save changes to Untitled before closing?");

    click(&mut harness, "Cancel");
    request_close(&mut harness);
    run_collecting_commands(&mut harness, 2);
    harness.get_by_label("Don't Save").click();
    let commands = run_collecting_commands(&mut harness, 3);
    assert!(commands.contains(&egui::ViewportCommand::Close));
    assert!(!commands.contains(&egui::ViewportCommand::CancelClose));

    // The close that follows goes through.
    request_close(&mut harness);
    let commands = run_collecting_commands(&mut harness, 2);
    assert!(!commands.contains(&egui::ViewportCommand::CancelClose));
}

// ---------- Renaming ----------

/// Focus the text field labelled `label`, replace its text with `text` and finish with `key`.
fn type_into(harness: &mut Harness<'_, App>, label: &str, text: &str, key: Option<Key>) {
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, label)
        .focus();
    harness.run_steps(2);
    press(harness, Modifiers::COMMAND, Key::A);
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, label)
        .type_text(text);
    harness.run_steps(2);
    if let Some(key) = key {
        press(harness, Modifiers::NONE, key);
    }
}

#[test]
fn elements_are_renamed_in_the_inspector() {
    let mut harness = harness(app());
    harness.state_mut().state.select_element(1);
    harness.run_steps(2);

    type_into(&mut harness, "Name", "Bridge", Some(Key::Enter));
    assert_eq!(element(&harness, 1).name, "Bridge");
    harness.get_by_label("Element: Bridge");
    assert_eq!(
        harness.state().state.playhead_position,
        0,
        "Enter went to the field"
    );
    // The whole edit is one undo step.
    press(&mut harness, Modifiers::COMMAND, Key::Z);
    assert_eq!(element(&harness, 1).name, "Crossfade");

    type_into(&mut harness, "Name", "Nope", Some(Key::Escape));
    assert_eq!(element(&harness, 1).name, "Crossfade", "Escape abandons it");
    type_into(&mut harness, "Name", "   ", Some(Key::Enter));
    assert_eq!(
        element(&harness, 1).name,
        "Crossfade",
        "a blank name is ignored"
    );

    // Clicking elsewhere finishes the edit too.
    type_into(&mut harness, "Name", "Outro", None);
    assert_eq!(
        element(&harness, 1).name,
        "Crossfade",
        "not until it is finished"
    );
    let pos = egui::pos2(600.0, 950.0);
    harness.input_mut().events.extend([
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        },
    ]);
    harness.run_steps(1);
    harness.input_mut().events.push(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    harness.run_steps(2);
    assert_eq!(element(&harness, 1).name, "Outro");
}

#[test]
fn tracks_are_renamed_reordered_and_deleted() {
    let mut harness = harness(app());
    for _ in 0..2 {
        harness
            .state_mut()
            .engine
            .send(EngineMessage::AddLayerToCue {
                bank_id: 0,
                cue_id: 0,
            });
    }
    harness.run_steps(3);
    let tracks = |harness: &Harness<'_, App>| -> Vec<String> {
        let bank = harness.state().engine.session().get_bank(0).unwrap();
        let cue = bank.get_cue(0).unwrap();
        cue.layers.iter().map(|l| l.name.clone()).collect()
    };
    assert_eq!(tracks(&harness), ["Layer 0", "Layer 1", "Layer 2"]);

    // Rename: the name is a text field holding it (its text run, a child, matches too).
    harness.get_all_by_value("Layer 1").next().unwrap().focus();
    harness.run_steps(2);
    press(&mut harness, Modifiers::COMMAND, Key::A);
    harness
        .get_all_by_value("Layer 1")
        .next()
        .unwrap()
        .type_text("Drums");
    harness.run_steps(2);
    press(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(tracks(&harness), ["Layer 0", "Drums", "Layer 2"]);

    // Reorder: the first track cannot go up, the last cannot go down.
    harness
        .get_all_by_label("Move track up")
        .next()
        .unwrap()
        .click();
    harness
        .get_all_by_label("Move track down")
        .last()
        .unwrap()
        .click();
    harness.run_steps(3);
    assert_eq!(tracks(&harness), ["Layer 0", "Drums", "Layer 2"]);
    harness
        .get_all_by_label("Move track up")
        .nth(1)
        .unwrap()
        .click();
    harness.run_steps(3);
    assert_eq!(tracks(&harness), ["Drums", "Layer 0", "Layer 2"]);
    harness
        .get_all_by_label("Move track down")
        .next()
        .unwrap()
        .click();
    harness.run_steps(3);
    assert_eq!(tracks(&harness), ["Layer 0", "Drums", "Layer 2"]);

    // Delete the track holding the selected element: it and the selection go.
    harness.state_mut().state.select_element(0);
    harness.run_steps(2);
    harness
        .get_all_by_label("Delete track")
        .next()
        .unwrap()
        .click();
    harness.run_steps(3);
    assert_eq!(tracks(&harness), ["Drums", "Layer 2"]);
    assert_eq!(harness.state().state.selection.selected_element_id, None);
    harness
        .get_by_label("Select an element, a clip or a track (by its header) to edit its settings.");
    press(&mut harness, Modifiers::COMMAND, Key::Z);
    assert_eq!(tracks(&harness), ["Layer 0", "Drums", "Layer 2"]);
    assert_eq!(element_names(&harness), ["Conditional", "Crossfade"]);
}

// ---------- Timeline navigation ----------

fn viewport(harness: &Harness<'_, App>) -> (f32, i64) {
    let v = &harness.state().state.viewport;
    (v.zoom, v.view_offset_samples)
}

/// Move the pointer `x` pixels into the timeline (on the first track) and turn the wheel.
fn wheel(harness: &mut Harness<'_, App>, x: f32, unit: egui::MouseWheelUnit, delta: egui::Vec2) {
    wheel_with(harness, x, unit, delta, Modifiers::NONE);
}

fn wheel_with(
    harness: &mut Harness<'_, App>,
    x: f32,
    unit: egui::MouseWheelUnit,
    delta: egui::Vec2,
    modifiers: Modifiers,
) {
    let rect = harness.state().state.viewport.timeline_rect;
    let pos = egui::pos2(rect.min.x + x, rect.min.y + 30.0);
    harness
        .input_mut()
        .events
        .push(egui::Event::PointerMoved(pos));
    harness.run_steps(1);
    harness.input_mut().events.push(egui::Event::MouseWheel {
        unit,
        delta,
        modifiers,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
    });
    // egui spreads a notch over about 0.1 s of frames; let it arrive in full.
    harness.run_steps(30);
}

#[test]
fn the_wheel_zooms_a_step_at_a_time_around_the_pointer() {
    let mut harness = harness(app());
    harness.state_mut().state.viewport.view_offset_samples = SR as i64;
    harness.run_steps(1);
    // 300 px in: 3 s past the 1 s offset at 100 px/s. Over element 1 (1 s to 2 s)? No: 4 s.
    let time_at = |harness: &Harness<'_, App>, x: f32| {
        let (zoom, offset) = viewport(harness);
        offset as f32 + x * SR as f32 / zoom
    };
    let before = time_at(&harness, 300.0);
    wheel(
        &mut harness,
        300.0,
        egui::MouseWheelUnit::Line,
        egui::vec2(0.0, 1.0),
    );
    let (zoom, _) = viewport(&harness);
    assert!(
        (zoom - 100.0 * 0.1f32.exp()).abs() < 0.01,
        "one notch zooms in ~10%: {zoom}"
    );
    assert!((time_at(&harness, 300.0) - before).abs() < 2.0 * SR as f32 / zoom);
    wheel(
        &mut harness,
        300.0,
        egui::MouseWheelUnit::Line,
        egui::vec2(0.0, -1.0),
    );
    assert!((viewport(&harness).0 - 100.0).abs() < 0.01, "and back out");

    // Over an element too (element 1 spans 1 s to 2 s: 0 to 100 px here).
    wheel(
        &mut harness,
        50.0,
        egui::MouseWheelUnit::Line,
        egui::vec2(0.0, 1.0),
    );
    assert!(viewport(&harness).0 > 105.0);
    // Ctrl+wheel and pinching zoom as well.
    let zoom = viewport(&harness).0;
    wheel_with(
        &mut harness,
        300.0,
        egui::MouseWheelUnit::Line,
        egui::vec2(0.0, 1.0),
        Modifiers::COMMAND,
    );
    let ctrl_zoom = viewport(&harness).0;
    assert!(
        ctrl_zoom > zoom && ctrl_zoom < zoom * 1.5,
        "{zoom} -> {ctrl_zoom}"
    );
}

#[test]
fn shift_wheel_and_sideways_swipes_scroll_through_time() {
    let mut harness = harness(app());
    // The movement arrives over several frames in fractions of a pixel: allow a few samples.
    let assert_view = |harness: &Harness<'_, App>, expected: i64| {
        let (zoom, offset) = viewport(harness);
        assert_eq!(zoom, 100.0, "no zooming");
        assert!((offset - expected).abs() <= 10, "{offset} vs {expected}");
    };
    // Shift+wheel down: later in time by one notch (40 points at 100 px/s).
    wheel_with(
        &mut harness,
        300.0,
        egui::MouseWheelUnit::Line,
        egui::vec2(0.0, -1.0),
        Modifiers::SHIFT,
    );
    assert_view(&harness, 40 * SR as i64 / 100);
    // A two-finger swipe to the left: later by 30 points, without zooming.
    wheel(
        &mut harness,
        300.0,
        egui::MouseWheelUnit::Point,
        egui::vec2(-30.0, 0.0),
    );
    assert_view(&harness, 70 * SR as i64 / 100);
    // Not before the start.
    wheel(
        &mut harness,
        300.0,
        egui::MouseWheelUnit::Point,
        egui::vec2(500.0, 0.0),
    );
    assert_eq!(viewport(&harness), (100.0, 0));
}

#[test]
fn fit_shows_the_whole_cue() {
    let mut harness = harness(app());
    harness.state_mut().state.viewport.view_offset_samples = 10 * SR as i64;
    click(&mut harness, "Fit");
    let width = harness.state().state.viewport.timeline_rect.width();
    let (zoom, offset) = viewport(&harness);
    assert_eq!(offset, 0);
    // The elements end at 2 s; that lands 95% of the way across.
    assert!(
        (2.0 * zoom - 0.95 * width).abs() < 0.5,
        "{zoom} px/s in {width} px"
    );
}

#[test]
fn the_view_follows_the_playhead_out_of_view_but_not_back() {
    let mut harness = harness(app());
    let width = harness.state().state.viewport.timeline_rect.width();
    let visible_samples = (width / 100.0 * SR as f32) as u64;
    let move_playhead = |harness: &mut Harness<'_, App>, position: u64| {
        harness.state_mut().state.playhead_position = position;
        harness.run_steps(1);
    };
    move_playhead(&mut harness, SR as u64 / 2);
    move_playhead(&mut harness, visible_samples + SR as u64);
    let offset = viewport(&harness).1;
    let expected = (visible_samples + SR as u64) as i64 - (0.1 * width / 100.0 * SR as f32) as i64;
    assert!(
        (offset - expected).abs() <= SR as i64 / 100,
        "{offset} vs {expected}"
    );

    // A wrap back to the start turns the page back.
    move_playhead(&mut harness, 0);
    assert_eq!(viewport(&harness).1, 0);

    // Scrolled away by hand, the view stays where it was put.
    harness.state_mut().state.viewport.view_offset_samples = 100 * SR as i64;
    move_playhead(&mut harness, SR as u64);
    move_playhead(&mut harness, 2 * SR as u64);
    assert_eq!(viewport(&harness).1, 100 * SR as i64);

    // Following off: the playhead leaves the view and the view stays.
    harness.state_mut().state.viewport.view_offset_samples = 0;
    move_playhead(&mut harness, SR as u64);
    click(&mut harness, "Follow");
    assert!(!harness.state().state.viewport.follow_playhead);
    move_playhead(&mut harness, visible_samples + SR as u64);
    assert_eq!(viewport(&harness).1, 0);
}

#[test]
fn middle_dragging_pans_and_the_timeline_area_is_where_it_is_drawn() {
    let mut harness = harness(app());
    harness.state_mut().state.viewport.view_offset_samples = SR as i64;
    harness.run_steps(1);
    let rect = harness.state().state.viewport.timeline_rect;
    let start = egui::pos2(rect.min.x + 400.0, rect.min.y + 30.0);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Middle,
        pressed,
        modifiers: Modifiers::NONE,
    };
    harness
        .input_mut()
        .events
        .extend([egui::Event::PointerMoved(start), button(start, true)]);
    harness.run_steps(1);
    // Drag 50 px to the right: the view moves 0.5 s earlier.
    for step in 1..=5 {
        let pos = start + egui::vec2(10.0 * step as f32, 0.0);
        harness
            .input_mut()
            .events
            .push(egui::Event::PointerMoved(pos));
        harness.run_steps(1);
    }
    harness
        .input_mut()
        .events
        .push(button(start + egui::vec2(50.0, 0.0), false));
    harness.run_steps(1);
    assert_eq!(viewport(&harness), (100.0, SR as i64 / 2));

    // The wheel just below the drawn timeline does nothing (it used to act there instead).
    let below = egui::pos2(rect.min.x + 300.0, rect.max.y + 40.0);
    harness.input_mut().events.extend([
        egui::Event::PointerMoved(below),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 1.0),
            modifiers: Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        },
    ]);
    harness.run_steps(2);
    assert_eq!(viewport(&harness).0, 100.0);
}

#[test]
fn the_centre_panel_fits_between_the_side_panels_in_a_small_window() {
    // The smallest window the editor allows, with every control of the transport row
    // showing (selection buttons and loop fields) and two tracks.
    let mut app = app();
    app.engine.send(EngineMessage::AddLayerToCue {
        bank_id: 0,
        cue_id: 0,
    });
    app.engine
        .send(EngineMessage::SetLoopEnabled { enabled: true });
    app.state.selection.selected_element_id = Some(0);
    app.state.selection.selected_clip_id = Some(0);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1024.0, 600.0))
        .build_ui_state(
            |ui, app: &mut App| draw_ui(&mut app.state, &mut app.engine, &NoDialogs, ui),
            app,
        );
    harness.run_steps(3);

    let inspector_left = harness.get_by_label("Inspector").rect().min.x;
    let rightmost = |label: &str| {
        harness
            .get_all_by_label(label)
            .map(|node| node.rect().max.x)
            .fold(f32::MIN, f32::max)
    };
    for label in [
        "Add Track",
        "Delete Element",
        "Next Pass",
        "Loop On",
        "Delete Clip",
    ] {
        let right = rightmost(label);
        assert!(
            right < inspector_left,
            "{label} ends at {right}, under the inspector at {inspector_left}"
        );
    }
    let timeline = harness.state().state.viewport.timeline_rect;
    assert!(
        timeline.max.x < inspector_left && timeline.width() > 100.0,
        "timeline {timeline:?}, inspector at {inspector_left}"
    );
    // The track headers are compact here, and keep to their column, left of the lanes.
    assert!(
        harness.query_by_label("Delete track").is_none(),
        "moving and deleting are left to the track menu"
    );
    let headers: Vec<_> = ["Master", "M", "S", "C"]
        .into_iter()
        .flat_map(|label| harness.get_all_by_label(label))
        .chain(harness.get_all_by_value("Layer 0"))
        .chain(harness.get_all_by_role(egui::accesskit::Role::SpinButton))
        // In the column: left of the lanes, from the ruler down.
        .filter(|node| node.rect().min.x < timeline.min.x && node.rect().min.y >= timeline.min.y)
        .map(|node| node.rect())
        .collect();
    assert!(headers.len() >= 10, "{headers:?}");
    for rect in headers {
        assert!(
            rect.max.x <= timeline.min.x,
            "{rect:?} reaches past the lanes at {}",
            timeline.min.x
        );
    }
}

// ---------- Drawing the lanes ----------

/// The snap grid's colour.
const GRID: egui::Color32 = egui::Color32::from_rgba_premultiplied(0, 0, 0, 25);

/// The snap grid's lines in the last frame, in paint order, with each one's position in the
/// frame's shapes.
fn grid_lines(harness: &Harness<'_, App>) -> Vec<usize> {
    harness
        .output()
        .shapes
        .iter()
        .enumerate()
        .filter(|(_, c)| matches!(&c.shape, egui::Shape::LineSegment { stroke, .. } if stroke.color == GRID))
        .map(|(i, _)| i)
        .collect()
}

#[test]
fn the_snap_grid_shows_over_the_tracks_and_thins_out_when_zoomed_out() {
    let mut harness = harness(app());
    let lanes = harness.state().state.viewport.timeline_rect;
    // Every 100 ms, at 100 px a second: a line every 10 px.
    let lines = grid_lines(&harness);
    assert!(!lines.is_empty());
    let track_bg = opentone_ui::ui::theme::of(&harness.ctx).track_bg_primary;
    let background = harness
        .output()
        .shapes
        .iter()
        .rposition(|c| matches!(&c.shape, egui::Shape::Rect(r) if r.fill == track_bg))
        .expect("a track is drawn");
    assert!(
        lines[0] > background,
        "the grid is painted over the track ({} before {background})",
        lines[0]
    );

    // A line every millisecond at 10 px a second would be a hundred to the pixel.
    let state = &mut harness.state_mut().state;
    state.snap_interval_samples = SR as u64 / 1000;
    state.viewport.zoom = 10.0;
    harness.run_steps(2);
    let lines = grid_lines(&harness).len();
    assert!(
        lines as f32 <= lanes.width() / 4.0,
        "{lines} lines across {} px",
        lanes.width()
    );
}

#[test]
fn the_lanes_scrolled_sideways_do_not_paint_over_the_track_headers() {
    let mut harness = harness(app());
    // Half a second in, so the first element starts left of the lanes.
    harness.state_mut().state.viewport.view_offset_samples = SR as i64 / 2;
    harness.run_steps(2);
    let lanes = harness.state().state.viewport.timeline_rect;
    let straddling: Vec<_> = harness
        .output()
        .shapes
        .iter()
        .filter(|c| {
            let rect = c.shape.visual_bounding_rect();
            rect.min.x < lanes.min.x - 1.0
                && rect.max.x > lanes.min.x + 1.0
                && rect.min.y >= lanes.min.y
                && rect.max.y <= lanes.max.y
                && c.clip_rect.min.x < lanes.min.x - 0.5
        })
        .map(|c| c.shape.visual_bounding_rect())
        .collect();
    assert!(straddling.is_empty(), "{straddling:?}");
}

// ---------- Right-click menus ----------

/// Screen position of timeline time `seconds`, `y` pixels into the first track.
fn timeline_pos(harness: &Harness<'_, App>, seconds: f32, y: f32) -> egui::Pos2 {
    let state = &harness.state().state;
    let rect = state.viewport.timeline_rect;
    let offset = state.viewport.view_offset_samples as f32 / SR as f32;
    egui::pos2(
        rect.min.x + (seconds - offset) * state.viewport.zoom,
        rect.min.y + state.config.ruler_height + y,
    )
}

fn right_click(harness: &mut Harness<'_, App>, pos: egui::Pos2) {
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    harness
        .input_mut()
        .events
        .push(egui::Event::PointerMoved(pos));
    harness.run_steps(1);
    harness.input_mut().events.push(button(true));
    harness.run_steps(1);
    harness.input_mut().events.push(button(false));
    // A new menu (an egui Area) is invisible for its first frames while it sizes itself.
    harness.run_steps(4);
}

fn elements_on_first_track(harness: &Harness<'_, App>) -> Vec<(String, u64, u64)> {
    let bank = harness.state().engine.session().get_bank(0).unwrap();
    let mut elements: Vec<_> = bank.get_cue(0).unwrap().layers[0]
        .elements
        .iter()
        .map(|e| (e.name.clone(), e.start_time_samples, e.duration_samples))
        .collect();
    elements.sort_by_key(|e| e.1);
    elements
}

#[test]
fn empty_track_space_gets_the_track_menu_even_with_an_element_selected() {
    let mut harness = harness(app());
    harness
        .state_mut()
        .engine
        .send(EngineMessage::AddElementToCue {
            bank_id: 0,
            cue_id: 0,
            layer_id: 0,
            element_type: ElementType::Sequential,
            name: "Later".into(),
            start_time_samples: 5 * SR as u64,
            duration_samples: SR as u64,
        });
    harness.state_mut().state.select_element(0);
    harness.run_steps(2);

    // At 3.33 s: snapped to the 100 ms grid, a second long.
    let pos = timeline_pos(&harness, 3.33, 70.0);
    right_click(&mut harness, pos);
    assert!(
        harness.query_by_label("Quantize to Grid").is_none(),
        "not the element menu"
    );
    click(&mut harness, "Add Empty Element Here");
    assert!(
        harness.query_by_label("Add Empty Element Here").is_none(),
        "closed"
    );
    let added = elements_on_first_track(&harness);
    assert_eq!(
        added[2],
        (
            "Element 4".into(),
            3 * SR as u64 + SR as u64 * 3 / 10,
            SR as u64
        )
    );

    // At 4.62 s, short of the element at 5 s: it stops there.
    let pos = timeline_pos(&harness, 4.62, 70.0);
    right_click(&mut harness, pos);
    click(&mut harness, "Add Empty Element Here");
    let added = elements_on_first_track(&harness);
    assert_eq!(
        added[3].1..added[3].1 + added[3].2,
        46 * SR as u64 / 10..5 * SR as u64
    );

    // Track entries are there too, in the empty space between the elements.
    let pos = timeline_pos(&harness, 2.5, 70.0);
    right_click(&mut harness, pos);
    harness.get_by_label("Delete Track");
    press(&mut harness, Modifiers::NONE, Key::Escape);
    assert!(
        harness.query_by_label("Delete Track").is_none(),
        "Escape closes it"
    );
}

#[test]
fn an_element_menu_acts_on_the_selection_it_belongs_to() {
    let mut harness = harness(app());
    let state = &mut harness.state_mut().state;
    SelectionHandler::select_element_with_modifiers(state, 0, false);
    SelectionHandler::select_element_with_modifiers(state, 1, true);
    harness.run_steps(2);
    // Element 1 spans 1 s to 2 s; its lower half is below the clip lanes' labels.
    let pos = timeline_pos(&harness, 1.5, 70.0);
    right_click(&mut harness, pos);
    harness.get_by_label("Type (2 elements)").click();
    harness.run_steps(3);
    click(&mut harness, "Round Robin");
    for id in [0, 1] {
        assert_eq!(element(&harness, id).element_type, ElementType::RoundRobin);
    }
    assert!(harness.query_by_label("Add Empty Element Here").is_none());
}

#[test]
fn the_element_menu_quantizes() {
    let mut harness = harness(app());
    let ms = |ms: u64| SR as u64 * ms / 1000;
    // Element 1 off the 100 ms grid, at 1.04 s. (What quantizing does to clips is tested
    // in tests/handlers.rs.)
    harness
        .state_mut()
        .engine
        .send(EngineMessage::MoveElementInCue {
            bank_id: 0,
            cue_id: 0,
            element_id: 1,
            new_layer_id: 0,
            new_start_time_samples: ms(1040),
            new_duration_samples: SR as u64,
        });
    harness.state_mut().state.select_element(1);
    harness.run_steps(2);
    opentone_ui::ui::context_menu::ContextMenu::open(
        &mut harness.state_mut().state,
        egui::pos2(500.0, 400.0),
        opentone_core::state::MenuTarget::Element { element_id: 1 },
    );
    harness.run_steps(2);
    click(&mut harness, "Quantize to Grid");
    assert_eq!(element(&harness, 1).start_time_samples, ms(1000));
}

#[test]
fn the_clip_menu_edits_the_clip() {
    let mut harness = harness(app());
    harness.state_mut().state.select_clip(1);
    let pos = egui::pos2(500.0, 400.0);
    opentone_ui::ui::context_menu::ContextMenu::open(
        &mut harness.state_mut().state,
        pos,
        opentone_core::state::MenuTarget::Clip { clip_id: 1 },
    );
    harness.run_steps(2);
    assert!(harness.query_by_label("Add Empty Element Here").is_none());
    click(&mut harness, "Silence");
    assert_eq!(element(&harness, 0).clips[1].gain, 0.0);

    opentone_ui::ui::context_menu::ContextMenu::open(
        &mut harness.state_mut().state,
        pos,
        opentone_core::state::MenuTarget::Clip { clip_id: 1 },
    );
    harness.run_steps(2);
    click(&mut harness, "Select Its Element");
    assert_eq!(harness.state().state.selection.selected_element_id, Some(0));
    assert_eq!(harness.state().state.selection.selected_clip_id, None);
}

#[test]
fn the_ruler_menu_sets_the_loop_without_moving_the_playhead() {
    let mut harness = harness(app());
    let pos = timeline_pos(&harness, 2.0, -10.0); // on the ruler
    right_click(&mut harness, pos);
    assert_eq!(
        harness.state().state.playhead_position,
        0,
        "a right-click does not seek"
    );
    click(&mut harness, "Set Loop Start Here");
    let cue = |harness: &Harness<'_, App>| {
        let bank = harness.state().engine.session().get_bank(0).unwrap();
        let cue = bank.get_cue(0).unwrap();
        (cue.loop_enabled, cue.loop_start, cue.loop_end)
    };
    assert_eq!(cue(&harness), (true, 2 * SR as u64, 6 * SR as u64));

    let pos = timeline_pos(&harness, 3.0, -10.0);
    right_click(&mut harness, pos);
    click(&mut harness, "Set Loop End Here");
    assert_eq!(cue(&harness), (true, 2 * SR as u64, 3 * SR as u64));

    right_click(&mut harness, pos);
    click(&mut harness, "Move Playhead Here");
    assert_eq!(harness.state().state.playhead_position, 3 * SR as u64);
}

// ---------- Files dropped from the file manager ----------

/// A file dropped from the file manager, as the native backend reports one.
#[derive(Debug)]
struct DroppedPath(std::path::PathBuf);

impl egui::DroppedFile for DroppedPath {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

fn write_wav(path: &std::path::Path) {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: SR,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec).unwrap();
    writer.write_sample(0i16).unwrap();
    writer.finalize().unwrap();
}

#[test]
fn files_and_folders_dropped_on_the_window_are_imported() {
    let dir = temp_dir("dropped");
    let loose = dir.join("cello.wav");
    write_wav(&loose);
    let not_audio = dir.join("notes.mp3");
    std::fs::write(&not_audio, b"ID3 not something the engine decodes").unwrap();
    let folder = dir.join("takes");
    std::fs::create_dir_all(folder.join("old")).unwrap();
    for wav in [
        folder.join("b.WAV"),
        folder.join("a.wav"),
        folder.join("old/c.wav"),
    ] {
        write_wav(&wav);
    }
    std::fs::write(folder.join("readme.txt"), b"passed over").unwrap();

    let mut harness = harness(app());
    let drop = |harness: &mut Harness<'_, App>, paths: &[&std::path::Path]| {
        harness.input_mut().dropped_files.extend(
            paths
                .iter()
                .map(|p| Arc::new(DroppedPath(p.to_path_buf())) as egui::DroppedFileHandle),
        );
        harness.run_steps(2);
    };
    drop(&mut harness, &[&loose, &not_audio, &folder]);
    let listed: Vec<String> = harness
        .state()
        .state
        .imported_assets
        .iter()
        .map(|p| p.strip_prefix(&*dir.to_string_lossy()).unwrap().to_string())
        .collect();
    assert_eq!(
        listed,
        [
            "/cello.wav",
            "/takes/a.wav",
            "/takes/b.WAV",
            "/takes/old/c.wav"
        ]
    );
    assert_eq!(
        harness.state().state.status_message.as_deref(),
        Some("Imported 4 file(s); 1 not supported audio this can play: notes.mp3")
    );

    drop(&mut harness, &[&loose]);
    assert_eq!(harness.state().state.imported_assets.len(), 4);
    assert_eq!(
        harness.state().state.status_message.as_deref(),
        Some("1 already in Assets")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn imported_assets_are_an_unsaved_change() {
    let dir = temp_dir("asset_unsaved");
    let wav = dir.join("cello.wav");
    write_wav(&wav);
    let path = dir.join("song.rgxproj");
    let mut harness = harness(app());
    // As after a first "Save As": the session knows its file and nothing is unsaved.
    harness
        .state_mut()
        .engine
        .send(EngineMessage::SaveProject { path: path.clone() });
    harness.run_steps(2);
    assert_eq!(harness.state().state.window_title, "song.rgxproj - Regxis");

    harness
        .input_mut()
        .dropped_files
        .push(Arc::new(DroppedPath(wav.clone())) as egui::DroppedFileHandle);
    harness.run_steps(2);
    assert!(
        !harness.state().engine.is_modified(),
        "the session is as saved"
    );
    assert_eq!(harness.state().state.window_title, "song.rgxproj* - Regxis");
    harness.get_by_label("Modified");
    click(&mut harness, "New Project");
    harness.get_by_label("Save changes to song.rgxproj before starting a new project?");
    click(&mut harness, "Cancel");

    click(&mut harness, "Save");
    let saved = std::fs::File::open(&path).expect("Save wrote the project file");
    let project = opentone_format::project::load::load_project_from_reader(saved).unwrap();
    assert_eq!(project.assets.len(), 1, "with the asset");
    assert_eq!(harness.state().state.window_title, "song.rgxproj - Regxis");
    assert!(harness.query_by_label("Modified").is_none());
    click(&mut harness, "New Project");
    assert!(
        harness.query_by_label("Unsaved changes").is_none(),
        "nothing left to lose"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn parameters_are_defined_in_the_inspector() {
    let dir = temp_dir("parameters");
    let path = dir.join("song.rgxproj");
    let mut harness = harness(app());
    harness
        .state_mut()
        .engine
        .send(EngineMessage::SetElementBehaviorParams {
            bank_id: 0,
            cue_id: 0,
            element_id: 0,
            params: Some(serde_json::json!({"default_clip": 0, "rules": [
                {"target_clip": 1, "predicate":
                    {"kind": "ExternalParamCmp", "key": "tension", "op": "Gt", "value": 0.5}}
            ]})),
        });
    harness
        .state_mut()
        .engine
        .send(EngineMessage::SaveProject { path: path.clone() });
    harness.run_steps(3);
    harness.get_by_label("Starts at 0; any value.");

    click(&mut harness, "Define");
    let defined = |harness: &Harness<'_, App>| {
        harness
            .state()
            .engine
            .session()
            .parameters
            .get("tension")
            .copied()
    };
    assert_eq!(defined(&harness), Some(ParameterDef::new(0.0, 0.0, 1.0)));
    harness.get_by_label("default");
    harness.get_by_label("range");
    assert_eq!(harness.state().state.window_title, "song.rgxproj* - Regxis");

    // A test value is an unsaved change too.
    click(&mut harness, "Save");
    assert_eq!(harness.state().state.window_title, "song.rgxproj - Regxis");
    harness.state_mut().engine.set_parameter("tension", 0.7);
    harness.run_steps(2);
    assert_eq!(harness.state().state.window_title, "song.rgxproj* - Regxis");
    click(&mut harness, "Save");
    assert_eq!(harness.state().state.window_title, "song.rgxproj - Regxis");

    // Reset goes back to the default, which the file does not hold as the test value.
    click(&mut harness, "Reset");
    assert_eq!(harness.state().engine.parameter("tension"), 0.0);
    assert!(harness.query_by_label("Reset").is_none());
    assert_eq!(harness.state().state.window_title, "song.rgxproj* - Regxis");

    // What the file holds, and loading it back, are tested in tests/handlers.rs.

    // Speeds: the music glides to a value set instead of jumping there.
    type_number(&mut harness, "speed up", "0.5");
    type_number(&mut harness, "down", "2");
    assert_eq!(
        defined(&harness),
        Some(ParameterDef::new(0.0, 0.0, 1.0).with_speed(0.5, 2.0))
    );
    harness.get_by_label_contains("passes through every value");
    harness.state_mut().engine.set_parameter_now("tension", 0.0);
    harness.state_mut().engine.send(EngineMessage::Play);
    harness.state_mut().engine.set_parameter("tension", 1.0);
    harness.run_steps(1);
    render(&mut harness, SR as usize / 2);
    let now = harness.state().engine.parameter_now("tension");
    assert!(
        (0.2..0.3).contains(&now),
        "a quarter of the way after half a second: {now}"
    );
    harness.get_by_label_contains("now 0.2");

    harness.get_by_label("Remove definition").click();
    harness.run_steps(3);
    assert_eq!(defined(&harness), None);

    // Removed while a field is being typed in: the field lets go of focus in the frame the
    // button is let go (egui's default), and must not define the parameter again then.
    click(&mut harness, "Define");
    harness
        .get_by_role_and_label(egui::accesskit::Role::SpinButton, "speed up")
        .focus();
    harness.run_steps(2);
    press(&mut harness, Modifiers::COMMAND, Key::A);
    harness
        .get_by_role_and_label(egui::accesskit::Role::SpinButton, "speed up")
        .type_text("3");
    harness.run_steps(1);
    // A click as a hand makes it: pressed, and let go a frame later.
    let at = harness.get_by_label("Remove definition").rect().center();
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    harness
        .input_mut()
        .events
        .push(egui::Event::PointerMoved(at));
    harness.run_steps(1);
    harness.input_mut().events.push(button(true));
    harness.run_steps(1);
    harness.input_mut().events.push(button(false));
    harness.run_steps(3);
    assert_eq!(defined(&harness), None, "removed");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- Waveforms ----------

/// Top edges of the waveform lines painted in the last frame, left to right.
fn waveform_tops(harness: &Harness<'_, App>) -> Vec<(f32, f32)> {
    let color = opentone_ui::ui::theme::of(&harness.ctx).clip_waveform;
    let mut tops: Vec<(f32, f32)> = harness
        .output()
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::LineSegment { points, stroke } if stroke.color == color => {
                Some((points[0].x, points[0].y.min(points[1].y)))
            }
            _ => None,
        })
        .collect();
    tops.sort_by(|a, b| a.partial_cmp(b).unwrap());
    tops
}

#[test]
fn clips_show_their_waveform_scaled_by_gain() {
    let mut harness = harness(app());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while harness
        .state()
        .state
        .waveforms
        .get("/audio/snare.wav")
        .is_none()
    {
        assert!(std::time::Instant::now() < deadline, "never computed");
        std::thread::sleep(std::time::Duration::from_millis(2));
        harness.run_steps(1);
    }
    harness.run_steps(1);
    // Both clips of element 0 are 0.1 s long: 10 px each at 100 px/s, less a pixel of margin.
    let loud = waveform_tops(&harness);
    assert!((16..=22).contains(&loud.len()), "{} lines", loud.len());

    for clip_id in [0, 1] {
        harness.state_mut().engine.send(EngineMessage::SetClipGain {
            clip_id,
            gain_db: f32::NEG_INFINITY,
        });
    }
    harness.run_steps(2);
    let silent = waveform_tops(&harness);
    assert_eq!(silent.len(), loud.len());
    for (l, s) in loud.iter().zip(&silent) {
        assert!(
            s.1 > l.1,
            "a silenced clip draws its centre line, below the 0.5 peaks"
        );
    }
}

// ---------- Auditioning assets ----------

#[test]
fn assets_are_auditioned_from_the_asset_list() {
    let dir = temp_dir("audition");
    let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
    write_wav(&a);
    write_wav(&b);
    let mut harness = harness(app());
    opentone_core::handlers::assets::import_paths(
        &mut harness.state_mut().state,
        [a.clone(), b.clone()],
    );
    harness.run_steps(2);
    let previewing =
        |harness: &Harness<'_, App>| harness.state().engine.previewing().map(str::to_string);

    harness.get_all_by_label("Listen").nth(1).unwrap().click();
    harness.run_steps(2);
    assert_eq!(previewing(&harness).as_deref(), Some(&*b.to_string_lossy()));
    assert_eq!(
        harness.get_all_by_label("Listen").count(),
        1,
        "the other can still be heard"
    );

    // Another one takes over; its button stops it.
    harness.get_by_label("Listen").click();
    harness.run_steps(2);
    assert_eq!(previewing(&harness).as_deref(), Some(&*a.to_string_lossy()));
    harness.get_by_label("Stop listening").click();
    harness.run_steps(2);
    assert_eq!(previewing(&harness), None);
    assert_eq!(harness.get_all_by_label("Listen").count(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- Dragging clips ----------

const S: u64 = SR as u64; // one second in samples

/// Snap off, so positions follow the pointer exactly (1 px = 480 samples at 100 px/s).
fn drag_app(setup: &[EngineMessage]) -> Harness<'static, App> {
    let mut harness = harness(app());
    harness.state_mut().state.snap_enabled = false;
    for message in setup {
        let message = match message {
            EngineMessage::MoveClip {
                clip_id,
                new_element_offset_samples,
                new_element_id,
            } => EngineMessage::MoveClip {
                clip_id: *clip_id,
                new_element_offset_samples: *new_element_offset_samples,
                new_element_id: *new_element_id,
            },
            EngineMessage::MoveElementInCue {
                element_id,
                new_start_time_samples,
                new_duration_samples,
                ..
            } => move_element(*element_id, *new_start_time_samples, *new_duration_samples),
            _ => unreachable!(),
        };
        harness.state_mut().engine.send(message);
        harness.run_steps(1);
    }
    harness.run_steps(2);
    harness
}

fn move_element(element_id: u64, start: u64, duration: u64) -> EngineMessage {
    EngineMessage::MoveElementInCue {
        bank_id: 0,
        cue_id: 0,
        element_id,
        new_layer_id: 0,
        new_start_time_samples: start,
        new_duration_samples: duration,
    }
}

fn place_clip(clip_id: u64, offset: u64) -> EngineMessage {
    EngineMessage::MoveClip {
        clip_id,
        new_element_offset_samples: offset,
        new_element_id: 0,
    }
}

/// Press the primary button at `from`, move `dx` pixels in steps, and release; `before_release`
/// sees the last frame of the drag.
fn drag(
    harness: &mut Harness<'_, App>,
    from: egui::Pos2,
    dx: f32,
    before_release: impl FnOnce(&Harness<'_, App>),
) {
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    harness
        .input_mut()
        .events
        .extend([egui::Event::PointerMoved(from), button(from, true)]);
    harness.run_steps(1);
    for step in 1..=5 {
        let pos = from + egui::vec2(dx * step as f32 / 5.0, 0.0);
        harness
            .input_mut()
            .events
            .push(egui::Event::PointerMoved(pos));
        harness.run_steps(1);
    }
    before_release(harness);
    harness
        .input_mut()
        .events
        .push(button(from + egui::vec2(dx, 0.0), false));
    harness.run_steps(3);
}

/// (start, duration) of an element and the offsets of its clips by ID.
fn layout(harness: &Harness<'_, App>, element_id: u64) -> (u64, u64, Vec<(u64, u64)>) {
    let e = element(harness, element_id);
    let mut clips: Vec<_> = e
        .clips
        .iter()
        .map(|c| (c.id, c.element_offset_samples))
        .collect();
    clips.sort();
    (e.start_time_samples, e.duration_samples, clips)
}

/// The kick clip (ID 0, 0.1 s) sits in the upper lane of element 0, the snare below.
const KICK_LANE: f32 = 20.0;

#[test]
fn a_dragged_clip_moves_within_its_element() {
    let mut harness = drag_app(&[]);
    let from = timeline_pos(&harness, 0.05, KICK_LANE);
    drag(&mut harness, from, 30.0, |_| {});
    assert_eq!(layout(&harness, 0), (0, S, vec![(0, 3 * S / 10), (1, 0)]));
}

/// A click whose press and release come in the same frame, as a quick tap on a touchpad.
fn tap(harness: &mut Harness<'_, App>, pos: egui::Pos2, button: egui::PointerButton) {
    let event = |pressed| egui::Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    };
    harness
        .input_mut()
        .events
        .push(egui::Event::PointerMoved(pos));
    harness.run_steps(1);
    harness
        .input_mut()
        .events
        .extend([event(true), event(false)]);
    harness.run_steps(4);
}

#[test]
fn a_clip_tapped_is_selected_and_its_menu_deletes_it_alone() {
    let mut harness = drag_app(&[]);
    let kick_at = timeline_pos(&harness, 0.05, KICK_LANE);
    harness.state_mut().state.select_element(1);
    tap(&mut harness, kick_at, egui::PointerButton::Primary);
    assert_eq!(harness.state().state.selection.selected_clip_id, Some(0));

    harness.state_mut().state.select_element(1);
    tap(&mut harness, kick_at, egui::PointerButton::Secondary);
    assert_eq!(harness.state().state.selection.selected_clip_id, Some(0));
    // Element 1 selected again with the menu open: the menu's Delete Clip (not the
    // transport bar's, which follows the selection) still deletes the kick.
    harness.state_mut().state.select_element(1);
    harness.run_steps(2);
    let menu_at = harness
        .state()
        .state
        .interaction
        .context_menu
        .as_ref()
        .unwrap()
        .position;
    harness
        .query_all_by_label_contains("Delete Clip")
        .find(|node| node.rect().min.x >= menu_at.x && node.rect().min.y >= menu_at.y)
        .expect("the menu's Delete Clip")
        .click();
    harness.run_steps(3);
    let clips: Vec<u64> = element(&harness, 0).clips.iter().map(|c| c.id).collect();
    assert_eq!(clips, [1], "the kick is gone");
    assert_eq!(layout(&harness, 1).0, S, "element 1 stays");
}

/// Zoomed in to 1000 px a second, so the kick clip (0.1 s) is 100 px wide.
fn zoomed_drag_app() -> Harness<'static, App> {
    let mut harness = drag_app(&[]);
    harness.state_mut().state.viewport.zoom = 1000.0;
    harness.run_steps(2);
    harness
}

fn kick(harness: &Harness<'_, App>) -> opentone_runtime::Clip {
    element(harness, 0)
        .clips
        .iter()
        .find(|c| c.id == 0)
        .cloned()
        .unwrap()
}

#[test]
fn dragging_a_clip_edge_trims_it() {
    let mut harness = zoomed_drag_app();
    // The right edge 30 px (0.03 s) to the left.
    let from = timeline_pos(&harness, 0.1, 25.0) - egui::vec2(1.0, 0.0);
    drag(&mut harness, from, -30.0, |_| {});
    let clip = kick(&harness);
    assert_eq!(
        (clip.source_offset_samples(), clip.len_samples()),
        (0, 7 * S / 100)
    );
    // The left edge 10 px to the right: it starts later in the file too.
    let from = timeline_pos(&harness, 0.0, 25.0) + egui::vec2(1.0, 0.0);
    drag(&mut harness, from, 10.0, |_| {});
    let clip = kick(&harness);
    assert_eq!(clip.element_offset_samples, S / 100);
    assert_eq!(
        (clip.source_offset_samples(), clip.len_samples()),
        (S / 100, 6 * S / 100)
    );

    // Trims of one clip within a second of each other undo together, as gain edits do.
    press(&mut harness, Modifiers::COMMAND, Key::Z);
    let clip = kick(&harness);
    assert_eq!(
        (clip.element_offset_samples, clip.len_samples()),
        (0, S / 10)
    );
}

#[test]
fn dragging_a_fade_handle_sets_the_fade() {
    let mut harness = zoomed_drag_app();
    // The handles sit in the band along the clip's top (from 10 px into the lane).
    let from = timeline_pos(&harness, 0.0, 13.0) + egui::vec2(1.0, 0.0);
    drag(&mut harness, from, 20.0, |_| {});
    let from = timeline_pos(&harness, 0.1, 13.0) - egui::vec2(1.0, 0.0);
    drag(&mut harness, from, -30.0, |_| {});
    let clip = kick(&harness);
    assert_eq!(
        (clip.fade_in_samples(), clip.fade_out_samples()),
        (2 * S / 100, 3 * S / 100)
    );
    assert_eq!(clip.element_offset_samples, 0, "the clip stays put");

    // Its fades are typed in the inspector too.
    harness.state_mut().state.select_clip(0);
    harness.run_steps(2);
    type_number(&mut harness, "Fade in", "0.05");
    assert_eq!(kick(&harness).fade_in_samples(), 5 * S / 100);
    type_number(&mut harness, "Start in file", "0.02");
    let clip = kick(&harness);
    assert_eq!(clip.source_offset_samples(), 2 * S / 100);
    assert_eq!(clip.len_samples(), 8 * S / 100, "kept inside the file");
}

#[test]
fn a_clip_pulled_further_stretches_its_element() {
    let mut harness = drag_app(&[move_element(1, 3 * S, S), place_clip(0, 85 * S / 100)]);
    let from = timeline_pos(&harness, 0.9, KICK_LANE);
    drag(&mut harness, from, 40.0, |harness| {
        // While dragging, the element's new outline is shown.
        let outlined = harness.output().shapes.iter().any(|c| {
            matches!(&c.shape, egui::Shape::Rect(r) if r.stroke.color == egui::Color32::LIGHT_BLUE)
        });
        assert!(outlined, "no stretch outline during the drag");
    });
    // The clip now starts at 1.25 s and ends at 1.35 s, and so does the element.
    assert_eq!(
        layout(&harness, 0),
        (0, 135 * S / 100, vec![(0, 125 * S / 100), (1, 0)])
    );
}

#[test]
fn a_dragged_element_moves_exactly_as_far_as_the_pointer() {
    // Element 1 (no clips) spans 1 s to 2 s; it moves when selected.
    let mut harness = drag_app(&[]);
    harness.state_mut().state.select_element(1);
    harness.run_steps(1);
    let from = timeline_pos(&harness, 1.5, 40.0);
    drag(&mut harness, from, 50.0, |_| {});
    assert_eq!(layout(&harness, 1).0, 15 * S / 10);
}

// ---------- What behaviors choose ----------

/// Render `frames` of audio (in engine-sized blocks), then draw a frame.
fn render(harness: &mut Harness<'_, App>, frames: usize) {
    let mut buf = vec![0.0f32; 512 * 2];
    let mut left = frames;
    while left > 0 {
        let n = left.min(512);
        let app = harness.state_mut();
        app.engine.poll_events().for_each(drop);
        app.audio.process_block(&mut buf[..n * 2]);
        left -= n;
    }
    harness.run_steps(2);
}

fn outlined_clips(harness: &Harness<'_, App>) -> usize {
    let color = opentone_ui::ui::theme::of(&harness.ctx).clip_playing_stroke;
    harness
        .output()
        .shapes
        .iter()
        .filter(|c| matches!(&c.shape, egui::Shape::Rect(r) if r.stroke.color == color))
        .count()
}

#[test]
fn the_editor_shows_what_each_element_chose_and_steps_through_passes() {
    // Element 0 as Round Robin over its two clips (kick, snare), looping on itself.
    let mut harness = harness(app());
    let engine = &mut harness.state_mut().engine;
    engine.send(EngineMessage::SetElementTypeInCue {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
        element_type: ElementType::RoundRobin,
    });
    engine.send(EngineMessage::SetLoopEnabled { enabled: true });
    engine.send(EngineMessage::SetLoopRange {
        start: 0,
        end: SR as u64,
    });
    harness.state_mut().state.select_element(0);
    render(&mut harness, 0); // let the engine take the edits
    harness.get_by_label("Not played yet");
    assert_eq!(outlined_clips(&harness), 0);

    click(&mut harness, "Play");
    render(&mut harness, 1024);
    harness.get_by_label("Pass 1: playing kick.wav");
    assert_eq!(outlined_clips(&harness), 1);
    // Round the loop: the next pass plays the other clip.
    render(&mut harness, SR as usize);
    harness.get_by_label("Pass 2: playing snare.wav");

    click(&mut harness, "Next Pass");
    render(&mut harness, 512);
    harness.get_by_label("Pass 3: playing kick.wav");

    click(&mut harness, "Stop");
    // Past the default fade (100 ms), after which the transport stops.
    render(&mut harness, SR as usize / 10 + 512);
    harness.get_by_label("Not played yet");
    assert_eq!(outlined_clips(&harness), 0);
}

// ---------- Polish ----------

/// Type `text` into the number field labelled `label` and press Enter.
fn type_number(harness: &mut Harness<'_, App>, label: &str, text: &str) {
    harness
        .get_by_role_and_label(egui::accesskit::Role::SpinButton, label)
        .focus();
    harness.run_steps(2);
    press(harness, Modifiers::COMMAND, Key::A);
    harness
        .get_by_role_and_label(egui::accesskit::Role::SpinButton, label)
        .type_text(text);
    harness.run_steps(1);
    press(harness, Modifiers::NONE, Key::Enter);
}

#[test]
fn element_start_and_length_are_typed_in_the_inspector() {
    let mut harness = harness(app());
    harness.state_mut().state.select_element(1); // 1 s to 2 s
    harness.run_steps(2);
    type_number(&mut harness, "Start", "2.5");
    assert_eq!(layout(&harness, 1).0, 5 * S / 2);
    type_number(&mut harness, "Length", "0.25");
    assert_eq!(layout(&harness, 1).1, S / 4);
    type_number(&mut harness, "Length", "0");
    assert_eq!(layout(&harness, 1).1, S / 100, "at least 10 ms");
    assert_eq!(
        harness.state().state.playhead_position,
        0,
        "Enter stayed in the field"
    );
}

#[test]
fn alt_dragging_a_clip_sets_its_gain() {
    let mut harness = drag_app(&[]);
    let gain_db = |harness: &Harness<'_, App>| 20.0 * element(harness, 0).clips[0].gain.log10();
    let from = timeline_pos(&harness, 0.05, KICK_LANE);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::ALT,
    };
    harness.input_mut().events.extend([
        egui::Event::ModifiersChanged(Modifiers::ALT),
        egui::Event::PointerMoved(from),
        button(from, true),
    ]);
    harness.run_steps(1);
    // Up 50 px in steps. (That the drag is one undo step is tested in tests/handlers.rs.)
    for step in 1..=10 {
        let pos = from - egui::vec2(0.0, 5.0 * step as f32);
        harness
            .input_mut()
            .events
            .push(egui::Event::PointerMoved(pos));
        harness.run_steps(1);
        if step == 5 {
            assert!(
                (gain_db(&harness) - 5.0).abs() < 0.01,
                "follows the pointer"
            );
        }
    }
    harness.input_mut().events.extend([
        button(from - egui::vec2(0.0, 50.0), false),
        egui::Event::ModifiersChanged(Modifiers::NONE),
    ]);
    harness.run_steps(3);
    assert!(
        (gain_db(&harness) - 10.0).abs() < 0.01,
        "{}",
        gain_db(&harness)
    );
    assert_eq!(
        layout(&harness, 0).2,
        vec![(0, 0), (1, 0)],
        "the clip did not move"
    );
}

#[test]
fn status_messages_expire() {
    let mut harness = harness(app());
    let message = |harness: &Harness<'_, App>| harness.state().state.status_message.clone();
    harness.state_mut().state.status_message = Some("Saved song.rgxproj".into());
    harness.run_steps(2);
    harness.get_by_label("Saved song.rgxproj");
    // The harness clock advances a quarter of a second per step.
    harness.run_steps(4 * 7);
    assert!(message(&harness).is_some(), "still up after 7 s");
    // A new message restarts the clock.
    harness.state_mut().state.status_message = Some("Imported 2 file(s)".into());
    harness.run_steps(4 * 7);
    assert!(message(&harness).is_some());
    harness.run_steps(4 * 2);
    assert_eq!(message(&harness), None, "gone after 8 s");
    assert!(harness.query_by_label("Imported 2 file(s)").is_none());
}

#[test]
fn question_mark_shows_the_shortcuts() {
    let mut harness = harness(app());
    press(&mut harness, Modifiers::SHIFT, Key::Questionmark);
    harness.get_by_label("Alt+drag a clip up or down");
    harness.get_by_label("Set its gain");
    press(&mut harness, Modifiers::NONE, Key::Space);
    assert!(
        !harness.state().engine.is_playing(),
        "other keys wait while it is open"
    );
    press(&mut harness, Modifiers::NONE, Key::Escape);
    assert!(
        harness.query_by_label("Set its gain").is_none(),
        "Escape closes it"
    );
    press(&mut harness, Modifiers::SHIFT, Key::Questionmark);
    press(&mut harness, Modifiers::SHIFT, Key::Questionmark);
    assert!(
        harness.query_by_label("Set its gain").is_none(),
        "? toggles it"
    );

    // The status bar's button opens it too.
    click(&mut harness, "?");
    harness.get_by_label("Set its gain");
}

// ---------- Missing audio ----------

#[test]
fn missing_files_are_shown_and_relinked_from_one_folder() {
    let dir = temp_dir("relink");
    for name in ["a.wav", "b.wav"] {
        write_wav(&dir.join(name));
    }
    let mut harness = harness(app());
    // Element 1 holds clips of two files that have moved.
    let mut session = harness.state().engine.session().clone();
    let target = session
        .get_bank_mut(0)
        .unwrap()
        .get_cue_mut(0)
        .unwrap()
        .layers[0]
        .elements
        .iter_mut()
        .find(|e| e.id == 1)
        .unwrap();
    for (offset, name) in [(0, "a.wav"), (SR as u64 / 2, "b.wav")] {
        let mut clip = opentone_runtime::Clip::missing(format!("/gone/{name}"), name, offset, 4800);
        clip.id = 10 + offset;
        clip.element_id = 1;
        target.add_clip(clip);
    }
    harness
        .state_mut()
        .engine
        .replace_session(session, Some((0, 0)));
    let missing = |harness: &Harness<'_, App>| {
        harness
            .state()
            .state
            .session
            .as_ref()
            .map_or(0, |s| s.missing_files.len())
    };
    let wait_for = |harness: &mut Harness<'_, App>, count: usize| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while missing(harness) != count || harness.state().engine.loads_in_progress() > 0 {
            assert!(
                std::time::Instant::now() < deadline,
                "still {} missing",
                missing(harness)
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
            harness.run_steps(1);
        }
        harness.run_steps(1);
    };
    wait_for(&mut harness, 2);
    harness.get_by_label("2 file(s) missing");
    assert_eq!(element(&harness, 1).clips.len(), 2, "the clips are kept");

    // The clip menu offers to find it.
    opentone_ui::ui::context_menu::ContextMenu::open(
        &mut harness.state_mut().state,
        egui::pos2(500.0, 400.0),
        opentone_core::state::MenuTarget::Clip { clip_id: 10 },
    );
    harness.run_steps(4);
    harness.get_by_label("Locate File…");
    press(&mut harness, Modifiers::NONE, Key::Escape);

    // Found one: the other is in the same folder, and comes too.
    let app = harness.state_mut();
    opentone_core::handlers::commands::relink(
        &mut app.state,
        &mut app.engine,
        "/gone/a.wav",
        &dir.join("a.wav"),
    );
    wait_for(&mut harness, 0);
    let relinked = element(&harness, 1);
    assert!(
        relinked.clips.iter().all(|c| c.data.is_some()),
        "their audio loaded"
    );
    assert!(
        relinked
            .clips
            .iter()
            .all(|c| c.asset_id.starts_with(&*dir.to_string_lossy())),
        "both point into the folder"
    );
    let message = harness.state().state.status_message.clone().unwrap();
    assert!(message.starts_with("Relinked 2 files"), "{message}");
    assert!(harness.query_by_label("2 file(s) missing").is_none());

    press(&mut harness, Modifiers::COMMAND, Key::Z);
    wait_for(&mut harness, 2);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- Session settings ----------

#[test]
fn master_volume_fade_and_load_priority_are_set_in_the_editor() {
    use egui::accesskit::Role;
    let mut harness = harness(app());
    let settings = |harness: &Harness<'_, App>| {
        let s = &harness.state().engine.session().global_settings;
        (s.master_volume, s.fade_ms)
    };
    assert_eq!(settings(&harness), (1.0, 100));

    harness
        .get_by_role_and_label(Role::Slider, "Master")
        .set_value_accesskit(0.5);
    harness.run_steps(3);
    assert_eq!(settings(&harness).0, 0.5);

    harness
        .get_by_role_and_label(Role::SpinButton, "Fade")
        .set_value_accesskit(250.0);
    harness.run_steps(3);
    assert_eq!(settings(&harness).1, 250);

    harness
        .get_by_role_and_label(Role::ComboBox, "Load")
        .click();
    harness.run_steps(3);
    click(&mut harness, "On demand");
    let bank = harness.state().engine.session().get_bank(0).unwrap();
    assert_eq!(bank.load_priority, opentone_runtime::LoadPriority::OnDemand);
    assert!(bank.is_loaded, "the editor keeps the bank loaded");
}

#[test]
fn a_track_header_opens_the_track_menu() {
    let mut harness = harness(app());
    for _ in 0..2 {
        harness
            .state_mut()
            .engine
            .send(EngineMessage::AddLayerToCue {
                bank_id: 0,
                cue_id: 0,
            });
    }
    harness.run_steps(3);
    let tracks = |harness: &Harness<'_, App>| -> Vec<String> {
        let bank = harness.state().engine.session().get_bank(0).unwrap();
        let cue = bank.get_cue(0).unwrap();
        cue.layers.iter().map(|l| l.name.clone()).collect()
    };
    // In the margin of the second track's header, clear of its controls.
    let state = &harness.state().state;
    let lanes = state.viewport.timeline_rect;
    let pos = egui::pos2(
        lanes.min.x - state.config.track_header_width + 2.0,
        lanes.min.y + state.config.ruler_height + 1.5 * state.config.track_height,
    );
    right_click(&mut harness, pos);
    click(&mut harness, "Move Track Up");
    assert_eq!(tracks(&harness), ["Layer 1", "Layer 0", "Layer 2"]);
}

// ---------- Asset list ----------

#[test]
fn only_unused_assets_can_be_removed_and_undo_keeps_a_clip_s_file_listed() {
    use egui_kittest::kittest::NodeT;
    let mut harness = harness(app());
    let listed = ["kick", "snare", "pad", "hat"].map(|n| format!("/audio/{n}.wav"));
    let state = &mut harness.state_mut().state;
    state.imported_assets = listed.to_vec();
    state.saved_assets = listed.to_vec();
    harness.run_steps(2);
    let assets = |harness: &Harness<'_, App>| harness.state().state.imported_assets.clone();
    let removable = |harness: &Harness<'_, App>| -> Vec<bool> {
        harness
            .get_all_by_label("Remove from Assets")
            .map(|n| !n.accesskit_node().is_disabled())
            .collect()
    };
    // Kick and snare are played by the Conditional element's clips.
    assert_eq!(removable(&harness), [false, false, true, true]);

    harness
        .get_all_by_label("Remove from Assets")
        .nth(2)
        .unwrap()
        .click();
    harness.run_steps(3);
    assert_eq!(
        assets(&harness),
        ["/audio/kick.wav", "/audio/snare.wav", "/audio/hat.wav"]
    );
    harness.get_by_label("Removed pad.wav from Assets");
    assert!(
        harness.state().state.window_title.contains('*'),
        "an unsaved change"
    );
    click(&mut harness, "Remove unused");
    assert_eq!(assets(&harness), ["/audio/kick.wav", "/audio/snare.wav"]);

    // Once its clip is deleted, kick can go; undoing the deletion lists it again.
    harness.state_mut().state.select_clip(0);
    harness.run_steps(2);
    press(&mut harness, Modifiers::NONE, Key::Delete);
    assert_eq!(removable(&harness), [true, false]);
    harness
        .get_all_by_label("Remove from Assets")
        .next()
        .unwrap()
        .click();
    harness.run_steps(3);
    assert_eq!(assets(&harness), ["/audio/snare.wav"]);
    press(&mut harness, Modifiers::COMMAND, Key::Z);
    assert_eq!(element(&harness, 0).clips.len(), 2, "the clip is back");
    assert_eq!(assets(&harness), ["/audio/snare.wav", "/audio/kick.wav"]);
    assert!(
        harness
            .query_by_label("Remove unused")
            .is_some_and(|b| b.accesskit_node().is_disabled()),
        "every file is used again"
    );
}

#[test]
fn an_asset_tile_is_selected_by_a_click_and_has_a_menu() {
    let mut harness = harness(app());
    let listed = ["kick", "pad"].map(|n| format!("/audio/{n}.wav"));
    let state = &mut harness.state_mut().state;
    state.imported_assets = listed.to_vec();
    state.saved_assets = listed.to_vec();
    harness.run_steps(2);

    harness.get_by_label("pad").click();
    harness.run_steps(3);
    assert_eq!(
        harness.state().state.selection.selected_asset_id.as_deref(),
        Some("/audio/pad.wav")
    );

    let pad = harness.get_by_label("pad").rect().center();
    right_click(&mut harness, pad);
    // The row's close button and the menu's entry.
    assert_eq!(harness.get_all_by_label("Remove from Assets").count(), 3);
    harness.key_press(Key::Escape);
    harness.run_steps(3);

    // The tile still drags onto a track: empty space there gets a new element.
    let to = timeline_pos(&harness, 3.0, 10.0);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    harness
        .input_mut()
        .events
        .extend([egui::Event::PointerMoved(pad), button(pad, true)]);
    harness.run_steps(1);
    for step in 1..=5 {
        let pos = pad + (to - pad) * step as f32 / 5.0;
        harness
            .input_mut()
            .events
            .push(egui::Event::PointerMoved(pos));
        harness.run_steps(1);
    }
    harness.input_mut().events.push(button(to, false));
    harness.run_steps(3);
    assert!(
        elements_on_first_track(&harness)
            .iter()
            .any(|(name, start, _)| name == "pad.wav Element" && *start == 3 * SR as u64),
        "{:?}",
        elements_on_first_track(&harness)
    );
}

// ---------- Recent projects ----------

/// Run frames until a project started loading has been switched to.
fn finish_loading(harness: &mut Harness<'_, App>) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while harness.state().state.pending_project.is_some() {
        assert!(
            std::time::Instant::now() < deadline,
            "the load never finished"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
        harness.run_steps(1);
    }
    harness.run_steps(2);
}

#[test]
fn recent_projects_are_listed_reopened_and_cleared_of_missing_files() {
    use egui_kittest::kittest::NodeT;
    use opentone_core::recent::RecentProjects;
    let dir = temp_dir("recent");
    let list = dir.join("config/recent.json");
    let mut harness = harness(app());
    harness.state_mut().state.recent = Some(RecentProjects::load(list.clone()));
    let recent = |harness: &Harness<'_, App>| -> Vec<std::path::PathBuf> {
        let state = &harness.state().state;
        state.recent.as_ref().unwrap().projects().to_vec()
    };

    // Saving puts the project on the list (and in the file).
    let song = dir.join("song.rgxproj");
    harness
        .state_mut()
        .engine
        .send(EngineMessage::SaveProject { path: song.clone() });
    harness.run_steps(2);
    click(&mut harness, "Save");
    assert_eq!(recent(&harness), std::slice::from_ref(&song));
    assert_eq!(
        RecentProjects::load(list.clone()).projects(),
        std::slice::from_ref(&song)
    );

    // Opened from the menu, after asking about unsaved changes.
    click(&mut harness, "New Project");
    harness
        .state_mut()
        .engine
        .send(EngineMessage::AddLayerToCue {
            bank_id: 0,
            cue_id: 0,
        });
    harness.run_steps(2);
    click(&mut harness, "Recent");
    click(&mut harness, "song.rgxproj");
    harness.get_by_label("Save changes to Untitled before loading another project?");
    click(&mut harness, "Don't Save");
    finish_loading(&mut harness);
    assert_eq!(
        opentone_core::handlers::project::project_name(&harness.state().state),
        "song.rgxproj"
    );
    assert_eq!(element_names(&harness), ["Conditional", "Crossfade"]);

    // A file that is gone is listed but cannot be opened, and can be cleared.
    let gone = dir.join("gone.rgxproj");
    let state = &mut harness.state_mut().state;
    state.recent.as_mut().unwrap().add(&gone).unwrap();
    click(&mut harness, "Recent");
    assert!(
        harness
            .get_by_label("gone.rgxproj")
            .accesskit_node()
            .is_disabled()
    );
    click(&mut harness, "Remove 1 missing");
    assert_eq!(recent(&harness), std::slice::from_ref(&song));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_last_project_reopens_at_startup_unless_turned_off() {
    use opentone_core::recent::RecentProjects;
    let dir = temp_dir("reopen");
    let list = dir.join("recent.json");
    let song = dir.join("song.rgxproj");
    // Write a project to reopen.
    let mut first = harness(app());
    first
        .state_mut()
        .engine
        .send(EngineMessage::SaveProject { path: song.clone() });
    first.run_steps(2);
    click(&mut first, "Save");
    RecentProjects::load(list.clone()).add(&song).unwrap();

    let start = |list: &std::path::Path| {
        let (engine, audio) = create_engine(SR, 2);
        let mut state = DawState::new(SR);
        state.recent = Some(RecentProjects::load(list.to_path_buf()));
        opentone_core::handlers::project::reopen_last_project(&mut state, &engine);
        harness(App {
            state,
            engine,
            audio,
        })
    };
    let mut reopened = start(&list);
    finish_loading(&mut reopened);
    assert_eq!(
        opentone_core::handlers::project::project_name(&reopened.state().state),
        "song.rgxproj"
    );

    // Turned off from the menu: the next start is empty.
    click(&mut reopened, "Recent");
    click(&mut reopened, "Reopen last project at startup");
    let fresh = start(&list);
    assert!(fresh.state().state.pending_project.is_none());
    assert_eq!(
        opentone_core::handlers::project::project_name(&fresh.state().state),
        "Untitled"
    );

    // On again, but the file is gone: say so and start empty.
    RecentProjects::load(list.clone())
        .set_reopen_last(true)
        .unwrap();
    std::fs::remove_file(&song).unwrap();
    let missing = start(&list);
    let message = missing.state().state.status_message.clone().unwrap();
    assert!(message.contains("was not found"), "{message}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- Copy and paste ----------

/// Each track of a cue: its elements' names, starts in seconds and clip counts.
fn cue_layout(
    harness: &Harness<'_, App>,
    bank_id: u64,
    cue_id: u64,
) -> Vec<Vec<(String, f32, usize)>> {
    let session = harness.state().engine.session();
    let cue = session.get_bank(bank_id).unwrap().get_cue(cue_id).unwrap();
    cue.layers
        .iter()
        .map(|l| {
            l.elements
                .iter()
                .map(|e| {
                    let start = e.start_time_samples as f32 / SR as f32;
                    (e.name.clone(), start, e.clips.len())
                })
                .collect()
        })
        .collect()
}

#[test]
fn copied_elements_paste_into_other_cues_and_banks() {
    let mut harness = harness(app());
    let state = &mut harness.state_mut().state;
    SelectionHandler::select_element_with_modifiers(state, 0, false);
    SelectionHandler::select_element_with_modifiers(state, 1, true);
    harness.run_steps(2);
    press(&mut harness, Modifiers::COMMAND, Key::C);
    assert_eq!(
        harness.state().state.status_message.as_deref(),
        Some("Copied 2 element(s)")
    );

    // A new, empty cue: the paste adds the track it needs.
    click(&mut harness, "New Cue");
    click(&mut harness, "Cue 2");
    harness.state_mut().state.playhead_position = 2 * SR as u64;
    press(&mut harness, Modifiers::COMMAND, Key::V);
    let pasted = vec![vec![
        ("Conditional".to_string(), 2.0, 2),
        ("Crossfade".to_string(), 3.0, 0),
    ]];
    assert_eq!(cue_layout(&harness, 0, 1), pasted);
    let cue = harness
        .state()
        .engine
        .session()
        .get_bank(0)
        .unwrap()
        .get_cue(1)
        .unwrap()
        .clone();
    let element = &cue.layers[0].elements[0];
    assert_eq!(
        element.element_type,
        ElementType::Conditional,
        "behavior and all"
    );
    assert_eq!(element.clips[0].asset_id, "/audio/kick.wav");
    let selected = opentone_core::handlers::commands::selected_elements(&harness.state().state);
    let ids: Vec<u64> = cue.layers[0].elements.iter().map(|e| e.id).collect();
    assert_eq!(selected, ids, "what was pasted is selected");
    assert_eq!(
        harness.state().state.imported_assets,
        ["/audio/kick.wav", "/audio/snare.wav"],
        "its audio is listed in Assets"
    );
    // Into another bank too.
    click(&mut harness, "New Bank");
    click(&mut harness, "Bank 2");
    click(&mut harness, "New Cue");
    click(&mut harness, "Cue 1");
    press(&mut harness, Modifiers::COMMAND, Key::V);
    assert_eq!(cue_layout(&harness, 1, 0), pasted);
}

#[test]
fn a_paste_in_the_way_moves_later_and_cut_and_paste_here_work() {
    let mut harness = harness(app());
    // Copy the Crossfade element (1 s to 2 s) and paste it at 0.5 s: both elements are in
    // the way, so it goes after them.
    harness.state_mut().state.select_element(1);
    harness.run_steps(2);
    press(&mut harness, Modifiers::COMMAND, Key::C);
    harness.state_mut().state.playhead_position = SR as u64 / 2;
    press(&mut harness, Modifiers::COMMAND, Key::V);
    let names = |harness: &Harness<'_, App>| -> Vec<(String, f32)> {
        cue_layout(harness, 0, 0)[0]
            .iter()
            .map(|(name, start, _)| (name.clone(), *start))
            .collect()
    };
    assert_eq!(
        names(&harness),
        [
            ("Conditional".into(), 0.0),
            ("Crossfade".into(), 1.0),
            ("Crossfade".into(), 2.0)
        ]
    );
    // Cut the pasted copy (it is selected), then paste it from the track menu at 4 s.
    press(&mut harness, Modifiers::COMMAND, Key::X);
    assert_eq!(names(&harness).len(), 2, "cut");
    let pos = timeline_pos(&harness, 4.0, 40.0);
    right_click(&mut harness, pos);
    // Menu entries are named with their shortcut.
    click(&mut harness, "Paste Here Ctrl+V");
    assert_eq!(names(&harness)[2], ("Crossfade".into(), 4.0));
}

#[test]
fn the_desktop_s_copy_and_paste_events_copy_and_paste_elements() {
    // egui-winit turns Ctrl+C / Ctrl+V into these events, not key presses; Ctrl+V gives one
    // only when the system clipboard holds something, which copying sees to.
    let mut harness = harness(app());
    harness.state_mut().state.select_element(1);
    harness.run_steps(2);
    harness.input_mut().events.push(egui::Event::Copy);
    harness.run_steps(1);
    assert_eq!(harness.state().state.clipboard.len(), 1);
    // The frame's output asks the platform to put the line on its clipboard.
    let copied = harness.output().platform_output.commands.clone();
    assert!(
        copied.iter().any(|c| matches!(c, egui::OutputCommand::CopyText(t) if t.starts_with("openTone: 1 element(s)"))),
        "a line for the system clipboard: {copied:?}"
    );
    harness.state_mut().state.playhead_position = 3 * SR as u64;
    harness.input_mut().events.push(egui::Event::Paste(
        "openTone: 1 element(s): Crossfade".into(),
    ));
    harness.run_steps(2);
    let starts: Vec<f32> = cue_layout(&harness, 0, 0)[0].iter().map(|e| e.1).collect();
    assert_eq!(starts, [0.0, 1.0, 3.0]);
}

// ---------- Files dropped onto a track ----------

/// A mono WAV file `seconds` long.
fn write_wav_seconds(path: &std::path::Path, seconds: f32) {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: SR,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec).unwrap();
    for _ in 0..(seconds * SR as f32) as usize {
        writer.write_sample(1000i16).unwrap();
    }
    writer.finalize().unwrap();
}

/// Drop `files` with the pointer at `pos` (without a native window, the drop position is
/// egui's pointer), then wait until the background loads are done.
fn drop_files_at(harness: &mut Harness<'_, App>, pos: egui::Pos2, files: &[&std::path::Path]) {
    harness
        .input_mut()
        .events
        .push(egui::Event::PointerMoved(pos));
    harness.run_steps(1);
    for file in files {
        harness
            .input_mut()
            .dropped_files
            .push(Arc::new(DroppedPath(file.to_path_buf())) as egui::DroppedFileHandle);
    }
    harness.run_steps(1);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while harness.state().engine.loads_in_progress() > 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "the loads never finished"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
        harness.run_steps(1);
    }
    harness.run_steps(2);
}

#[test]
fn files_dropped_on_a_track_are_placed_there() {
    let dir = temp_dir("drop_on_track");
    let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
    write_wav_seconds(&a, 0.5);
    write_wav_seconds(&b, 0.5);
    let mut harness = harness(app());
    // Empty space on the first track at 3 s.
    let pos = timeline_pos(&harness, 3.0, 40.0);
    drop_files_at(&mut harness, pos, &[&a, &b]);
    assert_eq!(
        cue_layout(&harness, 0, 0)[0],
        [
            ("Conditional".to_string(), 0.0, 2),
            ("Crossfade".to_string(), 1.0, 0),
            ("a.wav Element".to_string(), 3.0, 1),
            ("b.wav Element".to_string(), 3.5, 1),
        ]
    );
    let message = harness.state().state.status_message.clone().unwrap();
    assert!(
        message.ends_with("placed 2 files on Layer 0 from 00:03.00"),
        "{message}"
    );
    assert_eq!(
        harness.state().state.imported_assets.len(),
        2,
        "and in Assets"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn files_dropped_on_an_element_become_its_clips_and_elsewhere_only_go_to_assets() {
    let dir = temp_dir("drop_on_element");
    let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
    write_wav_seconds(&a, 0.25);
    write_wav_seconds(&b, 0.25);
    let mut harness = harness(app());
    // Into the Conditional element (0 s to 1 s), at 0.5 s.
    let pos = timeline_pos(&harness, 0.5, 40.0);
    drop_files_at(&mut harness, pos, &[&a, &b]);
    let clips: Vec<(String, u64)> = element(&harness, 0)
        .clips
        .iter()
        .map(|c| (c.name.clone(), c.element_offset_samples))
        .collect();
    let half = SR as u64 / 2;
    assert_eq!(
        clips,
        [
            ("kick.wav".to_string(), 0),
            ("snare.wav".to_string(), 0),
            ("a.wav".to_string(), half),
            ("b.wav".to_string(), half)
        ]
    );
    // On the Assets panel: imported, not placed.
    let c = dir.join("c.wav");
    write_wav_seconds(&c, 0.25);
    let assets = harness.get_by_label("Assets").rect().center();
    drop_files_at(&mut harness, assets, &[&c]);
    assert_eq!(cue_layout(&harness, 0, 0)[0].len(), 2);
    assert!(
        harness
            .state()
            .state
            .imported_assets
            .iter()
            .any(|p| p.ends_with("c.wav"))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- Rule feedback and parameter sliders ----------

#[test]
fn rules_are_marked_with_how_they_stand_and_defined_parameters_have_sliders() {
    use egui::accesskit::Role;
    let mut harness = harness(app());
    let engine = &mut harness.state_mut().engine;
    // First match: rule 1 plays snare above 0.5 tension; rule 2 is a coin toss; rule 3
    // always holds but comes after rule 1.
    engine.send(EngineMessage::SetElementBehaviorParams {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
        params: Some(json!({"default_clip": 0, "rules": [
            {"target_clip": 1, "priority": 0, "predicate":
                {"kind": "ExternalParamCmp", "key": "tension", "op": "Gt", "value": 0.5}},
            {"target_clip": 0, "priority": 1, "predicate":
                {"kind": "RandomChance", "probability": 0.5}},
            {"target_clip": 1, "priority": 2, "predicate": {"kind": "Always"}}
        ]})),
    });
    engine.send(EngineMessage::DefineParameter {
        name: "tension".into(),
        definition: Some(ParameterDef::new(0.2, 0.0, 1.0)),
    });
    harness.state_mut().state.select_element(0);
    harness.run_steps(3);
    let marks = |harness: &Harness<'_, App>| -> Vec<String> {
        [
            "plays now",
            "plays unless an earlier rule holds",
            "holds, not played",
            "does not hold",
            "decided in play",
            "never reached",
        ]
        .into_iter()
        .flat_map(|mark| {
            harness
                .query_all_by_label(mark)
                .map(move |_| mark.to_string())
                .collect::<Vec<_>>()
        })
        .collect()
    };
    // Tension 0.2: rule 1 fails, the coin toss is decided in play, rule 3 plays unless it
    // comes up.
    assert_eq!(
        marks(&harness),
        [
            "plays unless an earlier rule holds",
            "does not hold",
            "decided in play"
        ]
    );
    harness.get_by_label("Otherwise: not now");

    // The defined parameter is a slider across its range; at 0.8, rule 1 plays.
    harness
        .get_by_role_and_label(Role::Slider, "tension")
        .set_value_accesskit(0.8);
    harness.run_steps(3);
    assert_eq!(harness.state().engine.parameter("tension"), 0.8);
    // Rule 1 sure to play, the coin toss after it is never tossed.
    assert_eq!(
        marks(&harness),
        ["plays now", "holds, not played", "never reached"]
    );

    // Without its definition it is a number field again, taking any value.
    harness
        .state_mut()
        .engine
        .send(EngineMessage::DefineParameter {
            name: "tension".into(),
            definition: None,
        });
    harness.run_steps(3);
    assert!(
        harness
            .query_by_role_and_label(Role::Slider, "tension")
            .is_none()
    );
    harness.get_by_role_and_label(Role::SpinButton, "tension");
}

// ---------- Loop range from the ruler and the selection ----------

#[test]
fn shift_dragging_on_the_ruler_draws_the_loop() {
    let mut harness = harness(app());
    let cue = |harness: &Harness<'_, App>| {
        let bank = harness.state().engine.session().get_bank(0).unwrap();
        let cue = bank.get_cue(0).unwrap();
        (cue.loop_enabled, cue.loop_start, cue.loop_end)
    };
    let before = cue(&harness);
    assert!(!before.0);
    // Backwards, from 3 s to 1.5 s, in steps.
    let at = |harness: &Harness<'_, App>, seconds| timeline_pos(harness, seconds, -10.0);
    let from = at(&harness, 3.0);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::SHIFT,
    };
    harness.input_mut().events.extend([
        egui::Event::ModifiersChanged(Modifiers::SHIFT),
        egui::Event::PointerMoved(from),
        button(from, true),
    ]);
    harness.run_steps(1);
    for step in 1..=6 {
        let pos = at(&harness, 3.0 - 0.25 * step as f32);
        harness
            .input_mut()
            .events
            .push(egui::Event::PointerMoved(pos));
        harness.run_steps(1);
    }
    let to = at(&harness, 1.5);
    harness.input_mut().events.extend([
        button(to, false),
        egui::Event::ModifiersChanged(Modifiers::NONE),
    ]);
    harness.run_steps(2);
    assert_eq!(cue(&harness), (true, 3 * SR as u64 / 2, 3 * SR as u64));
    assert_eq!(
        harness.state().state.playhead_position,
        0,
        "the playhead stays"
    );
}

#[test]
fn the_loop_can_be_set_to_the_selection() {
    let mut harness = harness(app());
    let state = &mut harness.state_mut().state;
    SelectionHandler::select_element_with_modifiers(state, 0, false);
    SelectionHandler::select_element_with_modifiers(state, 1, true);
    harness.run_steps(2);
    let pos = timeline_pos(&harness, 1.5, 40.0); // on the Crossfade element
    right_click(&mut harness, pos);
    click(&mut harness, "Set Loop to Selection");
    let bank = harness.state().engine.session().get_bank(0).unwrap();
    let cue = bank.get_cue(0).unwrap();
    assert_eq!(
        (cue.loop_enabled, cue.loop_start, cue.loop_end),
        (true, 0, 2 * SR as u64)
    );
}

#[test]
fn normalised_waveforms_reach_full_height_whatever_the_level_but_silence_stays_flat() {
    let mut harness = harness(app());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while harness
        .state()
        .state
        .waveforms
        .get("/audio/snare.wav")
        .is_none()
    {
        assert!(std::time::Instant::now() < deadline, "never computed");
        std::thread::sleep(std::time::Duration::from_millis(2));
        harness.run_steps(1);
    }
    harness.run_steps(1);
    let tops = |harness: &Harness<'_, App>| -> Vec<f32> {
        waveform_tops(harness).iter().map(|t| t.1).collect()
    };
    let set_kick_gain = |harness: &mut Harness<'_, App>, gain_db| {
        harness.state_mut().engine.send(EngineMessage::SetClipGain {
            clip_id: 0,
            gain_db,
        });
        harness.run_steps(2);
    };
    // Both clips hold a steady 0.5 (each drawn in its own lane: they overlap).
    let level = tops(&harness);
    click(&mut harness, "Normalise");
    let normalised = tops(&harness);
    assert_eq!(normalised.len(), level.len());
    for (n, l) in normalised.iter().zip(&level) {
        assert!(n < l, "up to full height: {normalised:?} from {level:?}");
    }
    // Turned down, a clip draws the same normalised; at its level, lower.
    set_kick_gain(&mut harness, -12.0);
    assert_eq!(tops(&harness), normalised, "normalised whatever the gain");
    click(&mut harness, "Normalise");
    assert_ne!(tops(&harness), level, "at its level it draws lower");
    click(&mut harness, "Normalise");
    // Silenced, it still draws its centre line.
    set_kick_gain(&mut harness, f32::NEG_INFINITY);
    let silenced = tops(&harness);
    assert!(
        silenced.iter().zip(&normalised).any(|(s, n)| s > n),
        "{silenced:?}"
    );
}

// ---------- Markers, jump regions and changes of cue ----------

/// A point on the ruler's tick area (below its strip of markers and jump regions).
fn ruler_pos(harness: &Harness<'_, App>, seconds: f32) -> egui::Pos2 {
    let state = &harness.state().state;
    let rect = state.viewport.timeline_rect;
    let offset = state.viewport.view_offset_samples as f32 / SR as f32;
    egui::pos2(
        rect.min.x + (seconds - offset) * state.viewport.zoom,
        rect.min.y + state.config.ruler_height - 5.0,
    )
}

fn cue_of(harness: &Harness<'_, App>, cue_id: u64) -> opentone_runtime::Cue {
    let bank = harness.state().engine.session().get_bank(0).unwrap();
    bank.get_cue(cue_id).unwrap().clone()
}

/// Open the combo box labelled `combo` and pick `option` (in its popup, drawn last, should
/// the same words show elsewhere too).
fn choose(harness: &mut Harness<'_, App>, combo: &str, option: &str) {
    harness
        .get_by_role_and_label(egui::accesskit::Role::ComboBox, combo)
        .click();
    harness.run_steps(3);
    harness.get_all_by_label(option).last().unwrap().click();
    harness.run_steps(3);
}

#[test]
fn markers_and_jump_regions_are_added_on_the_ruler_and_edited_in_the_inspector() {
    let mut harness = drag_app(&[]);
    let at = ruler_pos(&harness, 0.5);
    right_click(&mut harness, at);
    click(&mut harness, "Add Marker Here");
    harness.run_steps(2);
    harness.get_by_label("Marker: Marker 1");
    let marker = cue_of(&harness, 0).markers[0].clone();
    assert_eq!((marker.name.as_str(), marker.position), ("Marker 1", S / 2));

    let name = harness.get_by_role_and_label(egui::accesskit::Role::TextInput, "Name");
    name.focus();
    harness.run_steps(2);
    press(&mut harness, Modifiers::COMMAND, Key::A);
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "Name")
        .type_text("exit");
    press(&mut harness, Modifiers::NONE, Key::Enter);
    type_number(&mut harness, "Position", "0.75");
    let marker = cue_of(&harness, 0).markers[0].clone();
    assert_eq!((marker.name.as_str(), marker.position), ("exit", 3 * S / 4));

    // A region two seconds long from where the menu was opened, selected.
    let at = ruler_pos(&harness, 1.0);
    right_click(&mut harness, at);
    click(&mut harness, "Add Jump Region Here");
    harness.run_steps(2);
    harness.get_by_label("Jump region");
    choose(&mut harness, "When", "a parameter says");
    choose(&mut harness, "Jump at", "the next marker");
    choose(&mut harness, "To", "marker \"exit\"");
    let jump = cue_of(&harness, 0).jumps[0].clone();
    assert_eq!((jump.start, jump.end), (S, 3 * S));
    assert_eq!(
        jump.condition.as_ref().map(|c| (c.key.as_str(), c.op)),
        Some(("intensity", opentone_runtime::CmpOp::Lt))
    );
    assert_eq!(
        jump.at,
        opentone_runtime::JumpAt::NextMarker { named: None }
    );
    assert_eq!(jump.to, opentone_runtime::JumpTo::Marker("exit".into()));

    // Delete removes the selected region; undo brings it back.
    press(&mut harness, Modifiers::NONE, Key::Delete);
    assert!(cue_of(&harness, 0).jumps.is_empty());
    press(&mut harness, Modifiers::COMMAND, Key::Z);
    assert_eq!(cue_of(&harness, 0).jumps.len(), 1);

    // M adds a marker at the playhead.
    harness.state_mut().state.playhead_position = S / 4;
    press(&mut harness, Modifiers::NONE, Key::M);
    let positions: Vec<u64> = cue_of(&harness, 0)
        .markers
        .iter()
        .map(|m| m.position)
        .collect();
    assert_eq!(positions, [3 * S / 4, S / 4]);
}

#[test]
fn a_cue_change_is_set_up_in_the_inspector_and_tried_from_the_bank_list() {
    let mut harness = harness(app());
    harness.state_mut().engine.send(EngineMessage::CreateCue {
        bank_id: 0,
        name: "Battle".into(),
    });
    harness.run_steps(2);
    harness.get_by_label("Cue: Default Cue");
    choose(&mut harness, "Leave", "at the next marker");
    choose(&mut harness, "Enter", "where the other cue was");
    let cue = cue_of(&harness, 0);
    assert_eq!(
        cue.leave.exit,
        opentone_runtime::ExitAt::NextMarker { named: None }
    );
    assert_eq!(cue.enter.entry, opentone_runtime::EnterAt::SamePosition);
    choose(&mut harness, "Leave", "at once");

    // While playing, the other cue's menu changes to it; the editor follows the change.
    harness.state_mut().engine.send(EngineMessage::Play);
    harness.run_steps(2);
    harness.get_by_label("Battle").click_secondary();
    harness.run_steps(3);
    click(&mut harness, "Change to This Cue");
    assert_eq!(harness.state().engine.pending_cue(), Some((0, 1)));
    // The editor polls the engine between blocks, as it does live.
    let mut buf = vec![0.0f32; 512 * 2];
    for _ in 0..20 {
        harness.state_mut().audio.process_block(&mut buf);
        harness.run_steps(1);
    }
    assert_eq!(harness.state().engine.active_cue(), Some((0, 1)));
    assert_eq!(harness.state().state.current_cue_id, Some(1));
}

#[test]
fn a_marker_is_dragged_along_the_ruler() {
    let mut harness = drag_app(&[]);
    harness.state_mut().engine.send(EngineMessage::AddMarker {
        bank_id: 0,
        cue_id: 0,
        name: "exit".into(),
        position: S / 2,
    });
    harness.run_steps(2);
    // On its flag, in the strip along the top of the ruler.
    let flag = {
        let state = &harness.state().state;
        let rect = state.viewport.timeline_rect;
        egui::pos2(
            rect.min.x + 0.5 * state.viewport.zoom + 2.0,
            rect.min.y + 5.0,
        )
    };
    drag(&mut harness, flag, 20.0, |_| {});
    assert_eq!(cue_of(&harness, 0).markers[0].position, 7 * S / 10);
}

#[test]
fn leave_enter_stinger_and_rules_are_set_in_the_cue_section() {
    let mut harness = harness(app());
    for name in ["Battle", "Bridge"] {
        harness.state_mut().engine.send(EngineMessage::CreateCue {
            bank_id: 0,
            name: name.into(),
        });
    }
    harness.state_mut().engine.send(EngineMessage::AddMarker {
        bank_id: 0,
        cue_id: 0,
        name: "up".into(),
        position: S / 2,
    });
    harness.run_steps(2);
    type_number(&mut harness, "Tail", "400");
    click(&mut harness, "Fade out over");
    choose(&mut harness, "Pickup from", "marker \"up\"");
    type_number(&mut harness, "Fade in", "25");
    choose(&mut harness, "Starts", "at the music's next marker");
    type_number(&mut harness, "Not again within", "300");
    let cue = cue_of(&harness, 0);
    assert_eq!(cue.leave.tail_ms, 400);
    assert_eq!(
        cue.leave.fade_out_ms,
        Some(100),
        "from the session's fade time"
    );
    assert_eq!(cue.enter.pickup_from.as_deref(), Some("up"));
    assert_eq!(cue.enter.fade_in_ms, 25);
    assert_eq!(
        cue.stinger,
        opentone_runtime::StingerSettings {
            at: opentone_runtime::StingerAt::NextMarker { named: None },
            not_within_ms: 300,
        }
    );

    // A rule for changes to Battle, through Bridge.
    click(&mut harness, "Add a rule");
    choose(&mut harness, "To", "Battle");
    click(&mut harness, "Through a bridge");
    choose(&mut harness, "Bridge", "Bridge");
    let rules = cue_of(&harness, 0).rules;
    assert_eq!(rules.len(), 1);
    assert_eq!((rules[0].to, rules[0].bridge), ((0, 1), Some((0, 2))));
    harness.get_by_label("Remove rule").click();
    harness.run_steps(3);
    assert!(cue_of(&harness, 0).rules.is_empty());
}

#[test]
fn beds_and_stingers_are_tried_from_the_bank_list_and_stopped_from_the_status_bar() {
    let mut harness = harness(app());
    harness.state_mut().engine.send(EngineMessage::CreateCue {
        bank_id: 0,
        name: "Rain".into(),
    });
    harness
        .state_mut()
        .engine
        .send(EngineMessage::AddLayerToCue {
            bank_id: 0,
            cue_id: 1,
        });
    harness
        .state_mut()
        .engine
        .send(EngineMessage::AddElementToCue {
            bank_id: 0,
            cue_id: 1,
            layer_id: 0,
            element_type: ElementType::Sequential,
            name: "rain".into(),
            start_time_samples: 0,
            duration_samples: S / 10,
        });
    harness.state_mut().engine.send(EngineMessage::AddClip {
        bank_id: 0,
        cue_id: 1,
        element_id: 0,
        clip: clip("rain.wav"),
    });
    harness.run_steps(2);
    harness.state_mut().engine.send(EngineMessage::Play);
    harness.run_steps(2);
    let mut buf = vec![0.0f32; 512 * 2];
    let mut play = |harness: &mut Harness<'_, App>, blocks: usize| {
        for _ in 0..blocks {
            harness.state_mut().audio.process_block(&mut buf);
            harness.run_steps(1);
        }
    };
    harness.get_by_label("Rain").click_secondary();
    harness.run_steps(3);
    click(&mut harness, "Play Alongside");
    play(&mut harness, 3);
    let voices: Vec<_> = harness.state().engine.voices().values().copied().collect();
    assert_eq!(voices, [(0, 1)]);
    harness.get_by_label("Also playing:");
    harness.get_by_label("Stop Rain").click();
    play(&mut harness, 3);
    assert_eq!(harness.state().engine.voices().len(), 1, "fading out");
    // Over the session's fade time (100 ms).
    play(&mut harness, 10);
    assert!(harness.state().engine.voices().is_empty());

    harness.get_by_label("Rain").click_secondary();
    harness.run_steps(3);
    click(&mut harness, "Play as Stinger");
    play(&mut harness, 1);
    assert_eq!(
        harness.state().engine.voices().len(),
        1,
        "playing once, over the music"
    );
    // The clip is 0.1 s long: the stinger is over after it.
    play(&mut harness, 12);
    assert!(harness.state().engine.voices().is_empty());
}

// ---------- The game's side ----------

#[test]
fn state_groups_are_set_up_in_the_bank_list_and_tried_while_playing() {
    let mut harness = harness(app());
    harness.state_mut().engine.send(EngineMessage::CreateCue {
        bank_id: 0,
        name: "Battle".into(),
    });
    harness.run_steps(2);
    harness.get_by_label("States").click();
    harness.run_steps(2);
    click(&mut harness, "Add a state group");
    click(&mut harness, "Add a state");
    click(&mut harness, "Add a state");
    let group =
        |harness: &Harness<'_, App>| harness.state().engine.session().state_groups[0].clone();
    assert_eq!(group(&harness).states.len(), 2);
    // The second state plays Battle.
    harness
        .get_all_by_role_and_label(egui::accesskit::Role::ComboBox, "cue")
        .nth(1)
        .unwrap()
        .click();
    harness.run_steps(3);
    // The popup's "Battle" (the bank list shows one too, further down).
    let combo_y = harness
        .get_all_by_role_and_label(egui::accesskit::Role::ComboBox, "cue")
        .nth(1)
        .unwrap()
        .rect()
        .top();
    harness
        .get_all_by_label("Battle")
        .min_by(|a, b| {
            let distance = |n: &egui_kittest::Node<'_>| (n.rect().top() - combo_y).abs();
            distance(a).total_cmp(&distance(b))
        })
        .unwrap()
        .click();
    harness.run_steps(3);
    assert_eq!(group(&harness).states[1].cue, Some((0, 1)));

    // While playing, its Set button changes the music as a game would.
    harness.state_mut().engine.send(EngineMessage::Play);
    harness.run_steps(2);
    harness.get_all_by_label("Set").nth(1).unwrap().click();
    harness.run_steps(2);
    assert_eq!(harness.state().engine.state("Group 1"), Some("State 2"));
    let mut buf = vec![0.0f32; 512 * 2];
    for _ in 0..12 {
        harness.state_mut().audio.process_block(&mut buf);
        harness.run_steps(1);
    }
    assert_eq!(harness.state().engine.active_cue(), Some((0, 1)));
}

#[test]
fn labels_and_ducking_are_set_in_the_editor() {
    let mut harness = harness(app());
    harness
        .state_mut()
        .engine
        .send(EngineMessage::DefineParameter {
            name: "tension".into(),
            definition: Some(ParameterDef::new(0.0, 0.0, 1.0)),
        });
    harness.run_steps(2);
    click(&mut harness, "Add a label");
    harness.state_mut().engine.set_parameter("tension", 1.0);
    harness.run_steps(2);
    click(&mut harness, "Add a label");
    let labels = harness.state().engine.session().parameter_labels["tension"].clone();
    assert_eq!(
        labels,
        [("label 1".to_string(), 0.0), ("label 2".to_string(), 1.0)]
    );
    choose(&mut harness, "Set to", "label 1");
    assert_eq!(harness.state().engine.parameter("tension"), 0.0);

    harness.get_by_label("Ducking").click();
    harness.run_steps(2);
    type_number(&mut harness, "Duck by", "-9");
    type_number(&mut harness, "attack", "40");
    let duck = harness.state().engine.session().global_settings.duck;
    assert_eq!((duck.depth_db, duck.attack_ms), (-9.0, 40));
    click(&mut harness, "Duck");
    assert!(harness.state().engine.is_ducked());
    click(&mut harness, "Duck");
    assert!(!harness.state().engine.is_ducked());
}

#[test]
fn the_editor_watches_a_running_game_over_its_live_link() {
    // The game: an engine of its own, playing its default cue, sharing it on a free port.
    let (mut game, mut game_audio) = opentone_runtime::create_engine(SR, 2);
    let port = game.enable_live_link(0).unwrap();
    game.send(EngineMessage::Play);

    let mut harness = harness(app());
    harness.state_mut().state.connect_open = true;
    harness.state_mut().state.live_port = port;
    harness.run_steps(2);
    click(&mut harness, "Connect");
    assert!(harness.state().state.live.is_some(), "connected");
    let mut buf = vec![0.0f32; 512 * 2];
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        game_audio.process_block(&mut buf);
        game.poll_events().for_each(drop);
        std::thread::sleep(std::time::Duration::from_millis(60));
        game.poll_events().for_each(drop);
        harness.run_steps(1);
        if harness
            .query_by_label_contains("music: Default Bank / Default Cue")
            .is_some()
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the Game panel never showed the cue"
        );
    }
    // The panel grows as the snapshot fills it: let it settle before clicking in it.
    harness.run_steps(3);
    click(&mut harness, "Disconnect");
    assert!(harness.state().state.live.is_none());
}

// ---------- Refinements: links, tempo, effects, random choice ----------

#[test]
fn paste_linked_and_unlink_and_duplicate_linked() {
    let mut harness = harness(app());
    harness.state_mut().state.select_element(0);
    harness.run_steps(2);
    press(&mut harness, Modifiers::COMMAND, Key::C);
    press(&mut harness, Modifiers::COMMAND | Modifiers::SHIFT, Key::V);
    let elements: Vec<Element> = cue_of(&harness, 0).layers[0].elements.clone();
    assert_eq!(elements.len(), 3);
    let pasted = elements.iter().find(|e| e.id == 2).unwrap();
    assert_eq!(
        pasted.start_time_samples,
        2 * S,
        "after the elements in the way"
    );
    assert!(pasted.link.is_some());
    assert_eq!(pasted.link, element(&harness, 0).link);

    // The inspector says so, and unlinks.
    harness.state_mut().state.select_element(2);
    harness.run_steps(3);
    harness.get_by_label("Linked with 1 other element");
    click(&mut harness, "Unlink");
    assert_eq!(element(&harness, 2).link, None);
    assert_eq!(element(&harness, 0).link, None, "the other is left alone");

    // Ctrl+Shift+D duplicates as links.
    harness.state_mut().state.clear_selection();
    harness.state_mut().state.select_element(1);
    harness.run_steps(2);
    press(&mut harness, Modifiers::COMMAND | Modifiers::SHIFT, Key::D);
    let copy = cue_of(&harness, 0).layers[0]
        .elements
        .iter()
        .max_by_key(|e| e.id)
        .cloned()
        .unwrap();
    assert!(copy.link.is_some() && copy.link == element(&harness, 1).link);
}

#[test]
fn a_tempo_marker_is_added_on_the_ruler_and_gives_beats_and_bars() {
    let mut harness = harness(app());
    let at = ruler_pos(&harness, 1.0);
    right_click(&mut harness, at);
    click(&mut harness, "Add Tempo Marker Here");
    harness.run_steps(2);
    let tempo = cue_of(&harness, 0).tempo;
    assert_eq!(tempo.len(), 1);
    assert_eq!((tempo[0].position, tempo[0].bpm), (S, 120.0));
    harness.get_by_label("Tempo marker: 120 4/4");

    // The metre set in the inspector; snapping to bars follows it.
    choose(&mut harness, "Metre", "8");
    assert_eq!(cue_of(&harness, 0).tempo[0].beat_unit, 8);
    harness.state_mut().state.snap_to = opentone_core::state::SnapTo::Bar;
    // 120 BPM in 4/8: bars every two seconds from 1 s.
    let snapper = harness.state().state.snapper();
    assert_eq!(snapper.snap((S * 22 / 10) as i64), 3 * S as i64);
    assert_eq!(
        snapper.snap((S / 2) as i64),
        S as i64,
        "before the marker: its bar"
    );
    assert_eq!(
        snapper.snap((S * 1214 / 10) as i64),
        121 * S as i64,
        "far past the cue and the playhead"
    );

    // Changes of cue can wait for the next bar.
    harness.state_mut().state.clear_selection();
    harness.run_steps(3);
    choose(&mut harness, "Leave", "on the next bar");
    assert_eq!(
        cue_of(&harness, 0).leave.exit,
        opentone_runtime::ExitAt::NextBar
    );
}

#[test]
fn an_effect_is_added_to_a_track_and_follows_a_parameter() {
    let mut harness = harness(app());
    harness.state_mut().state.select_layer(0);
    harness.run_steps(3);
    choose(&mut harness, "Add effect", "Low-pass");
    let effects = |harness: &Harness<'_, App>| cue_of(harness, 0).layers[0].effects.clone();
    assert_eq!(
        effects(&harness),
        [opentone_runtime::Effect::new(
            opentone_runtime::EffectKind::LowPass {
                cutoff_hz: 2000.0,
                q: 0.707
            }
        )]
    );
    harness.get_all_by_label("follows").next().unwrap().click();
    harness.run_steps(3);
    let follow = &effects(&harness)[0].follow;
    assert_eq!(follow.len(), 1);
    assert_eq!(
        (follow[0].setting.as_str(), follow[0].parameter.as_str()),
        ("cutoff_hz", "intensity")
    );
    assert_eq!(follow[0].points, [(0.0, 2000.0), (1.0, 2000.0)]);
    let session = harness.state().state.session.clone().unwrap();
    assert!(
        session
            .parameters
            .iter()
            .any(|p| p.name == "intensity" && p.is_read),
        "the parameter counts as read"
    );

    // Switched off, then removed.
    harness.get_all_by_label("Low-pass").next().unwrap().click();
    harness.run_steps(3);
    assert!(!effects(&harness)[0].enabled);
    click(&mut harness, "Remove effect");
    assert!(effects(&harness).is_empty());
}

#[test]
fn random_choice_is_set_in_the_inspector() {
    let mut harness = harness(app());
    harness
        .state_mut()
        .engine
        .send(EngineMessage::SetElementTypeInCue {
            bank_id: 0,
            cue_id: 0,
            element_id: 0,
            element_type: ElementType::Random,
        });
    harness.state_mut().state.select_element(0);
    harness.run_steps(3);
    click(&mut harness, "Shuffle");
    click(&mut harness, "Remember across plays");
    assert_eq!(
        element(&harness, 0).behavior_params,
        Some(json!({ "shuffle": true, "remember": true }))
    );
    let random = element(&harness, 0).random().clone();
    assert!(random.shuffle && random.remember);
    // A weight per clip, by its name.
    harness
        .get_by_role_and_label(egui::accesskit::Role::SpinButton, "snare.wav")
        .focus();
    harness.run_steps(2);
    press(&mut harness, Modifiers::COMMAND, Key::A);
    harness
        .get_by_role_and_label(egui::accesskit::Role::SpinButton, "snare.wav")
        .type_text("3");
    press(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(element(&harness, 0).random().weights, [1.0, 3.0]);
}

#[test]
fn unchecking_follows_on_a_track_effect_does_not_panic() {
    let mut harness = harness(app());
    harness.state_mut().state.select_layer(0);
    harness.run_steps(3);
    choose(&mut harness, "Add effect", "Low-pass");
    // Check `follows` on Cutoff, then uncheck it: must remove without panicking.
    harness.get_all_by_label("follows").next().unwrap().click();
    harness.run_steps(3);
    assert_eq!(cue_of(&harness, 0).layers[0].effects[0].follow.len(), 1);
    harness.get_all_by_label("follows").next().unwrap().click();
    harness.run_steps(3);
    assert!(cue_of(&harness, 0).layers[0].effects[0].follow.is_empty());
}

#[test]
fn four_or_more_overlapping_clips_stay_clickable() {
    let mut harness = harness(app());
    // Element 0 already has 2 overlapping clips at offset 0; add 3 more (5 lanes total).
    for i in 0..3 {
        let data = opentone_runtime::AudioData::new(
            format!("extra_{i}.wav"),
            format!("/audio/extra_{i}.wav"),
            SR,
            vec![vec![0.5; SR as usize / 2]],
        )
        .unwrap();
        harness.state_mut().engine.send(EngineMessage::AddClip {
            bank_id: 0,
            cue_id: 0,
            element_id: 0,
            clip: Clip::new(Arc::new(data), 0),
        });
    }
    harness.run_steps(3);
    assert_eq!(element(&harness, 0).clips.len(), 5);
    // Click lane 0 (y = 8 px into the 80 px track, 5 lanes = 16 px each) at 0.05 s.
    let pos = timeline_pos(&harness, 0.05, 8.0);
    harness.input_mut().events.extend([
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        },
    ]);
    harness.run_steps(1);
    harness.input_mut().events.push(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    harness.run_steps(2);
    assert!(
        harness.state().state.selection.selected_clip_id.is_some(),
        "clip in 5-lane stacked element is still clickable"
    );
}

#[test]
fn loop_handle_drags_smoothly_under_snap_and_releases_outside_window() {
    let mut harness = harness(app());
    harness
        .state_mut()
        .engine
        .send(EngineMessage::SetLoopEnabled { enabled: true });
    harness
        .state_mut()
        .engine
        .send(EngineMessage::SetLoopRange {
            start: 0,
            end: SR as u64,
        });
    harness.state_mut().state.snap_enabled = true;
    harness.state_mut().state.snap_interval_samples = SR as u64 / 2; // 0.5 s grid
    harness.run_steps(3);

    // Drag the loop end handle (at 1.0 s) rightwards to 2.0 s in small 0.05 s steps.
    let start_pos = timeline_pos(&harness, 1.0, 20.0);
    harness.input_mut().events.extend([
        egui::Event::PointerMoved(start_pos),
        egui::Event::PointerButton {
            pos: start_pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        },
    ]);
    harness.run_steps(1);
    for step in 1..=20 {
        let pos = timeline_pos(&harness, 1.0 + 0.05 * step as f32, 20.0);
        harness
            .input_mut()
            .events
            .push(egui::Event::PointerMoved(pos));
        harness.run_steps(1);
    }
    let end_after_drag = harness.state().state.loop_end;
    assert_eq!(
        end_after_drag,
        2 * SR as u64,
        "loop handle moved to 2.0 s across snap grid in small steps"
    );

    // Simulate leaving the window (`PointerGone` -> hover_pos() is None) and releasing there.
    let outside = egui::pos2(-50.0, -50.0);
    harness.input_mut().events.extend([
        egui::Event::PointerGone,
        egui::Event::PointerButton {
            pos: outside,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        },
    ]);
    harness.run_steps(1);

    // Moving the unpressed pointer back inside must NOT drag the loop handle further.
    let away = timeline_pos(&harness, 4.0, 20.0);
    harness
        .input_mut()
        .events
        .push(egui::Event::PointerMoved(away));
    harness.run_steps(2);
    assert_eq!(
        harness.state().state.loop_end,
        end_after_drag,
        "loop drag released cleanly after leaving window"
    );
}

#[test]
fn resizing_left_edge_past_right_edge_clamps_instead_of_teleporting() {
    let mut harness = harness(app());
    // Select Element 1 ("Crossfade", spanning 1.0 s..2.0 s = 48_000..96_000) so its resize
    // handles are active.
    harness.state_mut().state.select_element(1);
    harness.run_steps(2);
    let mut left_edge = timeline_pos(&harness, 1.0, 40.0);
    left_edge.x += 2.0; // inside the element's left resize handle
    let far_right = timeline_pos(&harness, 4.0, 40.0);
    harness.input_mut().events.extend([
        egui::Event::PointerMoved(left_edge),
        egui::Event::PointerButton {
            pos: left_edge,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        },
    ]);
    harness.run_steps(1);
    harness
        .input_mut()
        .events
        .push(egui::Event::PointerMoved(far_right));
    harness.run_steps(1);
    harness.input_mut().events.push(egui::Event::PointerButton {
        pos: far_right,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    harness.run_steps(3);
    let el = element(&harness, 1);
    assert_eq!(
        el.start_time_samples + el.duration_samples,
        2 * SR as u64,
        "right edge stayed fixed at 2.0 s: start={}, dur={}",
        el.start_time_samples,
        el.duration_samples
    );
}

#[test]
fn dragging_a_zero_length_jump_at_zero_does_not_panic() {
    let mut harness = harness(app());
    harness.state_mut().engine.send(EngineMessage::AddJump {
        bank_id: 0,
        cue_id: 0,
        start: 0,
        end: 0,
    });
    harness.run_steps(3);
    // Drag on the jump strip at t = 0 (y in top half of ruler).
    let at_zero = timeline_pos(&harness, 0.0, -24.0);
    let right = timeline_pos(&harness, 0.5, -24.0);
    harness.input_mut().events.extend([
        egui::Event::PointerMoved(at_zero),
        egui::Event::PointerButton {
            pos: at_zero,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        },
    ]);
    harness.run_steps(1);
    harness.input_mut().events.extend([
        egui::Event::PointerMoved(right),
        egui::Event::PointerButton {
            pos: right,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        },
    ]);
    harness.run_steps(2);
}

#[test]
fn switching_to_empty_bank_or_other_cue_clears_selection_and_active_cue() {
    let mut harness = harness(app());
    // Select clip 0 in Bank 0 / Cue 0, then create an empty Bank 1.
    harness.state_mut().state.select_clip(0);
    harness.state_mut().engine.send(EngineMessage::CreateBank {
        name: "Empty Bank".into(),
        load_priority: opentone_runtime::LoadPriority::Essential,
    });
    harness.run_steps(3);

    // Click "Empty Bank" in Bank Browser.
    click(&mut harness, "Empty Bank");
    assert_eq!(harness.state().state.current_bank_id, Some(1));
    assert_eq!(harness.state().state.current_cue_id, None);
    assert_eq!(harness.state().engine.active_cue(), None);
    assert!(harness.state().state.selection.selected_clip_id.is_none());
}

#[test]
fn a_drag_released_outside_the_window_ends() {
    let mut harness = harness(app());
    // The pointer is away (released outside the window): the drag is called off.
    harness.state_mut().state.interaction.dragging_element =
        Some(opentone_core::state::ElementDragState {
            element_id: 1,
            offset: opentone_core::utils::geometry::Vec2::ZERO,
            original_layer_id: 0,
        });
    harness.run_steps(2);
    assert!(harness.state().state.interaction.dragging_element.is_none());
    assert_eq!(
        element(&harness, 1).start_time_samples,
        SR as u64,
        "not moved"
    );

    // Back over the window with the button up, the release never seen: it ends there.
    let pos = timeline_pos(&harness, 3.0, 70.0);
    harness.state_mut().state.interaction.dragging_element =
        Some(opentone_core::state::ElementDragState {
            element_id: 1,
            offset: opentone_core::utils::geometry::Vec2::ZERO,
            original_layer_id: 0,
        });
    harness
        .input_mut()
        .events
        .push(egui::Event::PointerMoved(pos));
    harness.run_steps(2);
    assert!(harness.state().state.interaction.dragging_element.is_none());
}

#[test]
fn deleting_the_selected_track_drops_its_selection() {
    let mut harness = harness(app());
    harness.state_mut().state.selection.selected_layer_id = Some(0);
    let app = harness.state_mut();
    opentone_core::handlers::commands::delete_track(&mut app.state, &mut app.engine, 0);
    assert_eq!(harness.state().state.selection.selected_layer_id, None);
}

/// The editor with the loop on, from `start` to `end` seconds.
fn looping_app(start: f32, end: f32) -> Harness<'static, App> {
    let mut harness = harness(app());
    let engine = &mut harness.state_mut().engine;
    engine.send(EngineMessage::SetLoopEnabled { enabled: true });
    engine.send(EngineMessage::SetLoopRange {
        start: (start * SR as f32) as u64,
        end: (end * SR as f32) as u64,
    });
    harness.run_steps(3);
    harness
}

#[test]
fn a_loop_end_scrolled_under_the_track_headers_is_not_grabbed_there() {
    let mut harness = looping_app(0.0, 1.0);
    // Scrolled so the loop's end lies 30 px left of the lanes, under the track headers.
    let zoom = harness.state().state.viewport.zoom;
    harness.state_mut().state.viewport.view_offset_samples =
        ((1.0 + 30.0 / zoom) * SR as f32) as i64;
    harness.run_steps(2);
    let on_headers = timeline_pos(&harness, 1.0, 20.0);
    assert!(on_headers.x < harness.state().state.viewport.timeline_rect.min.x);
    drag(&mut harness, on_headers, 60.0, |_| {});
    assert_eq!(harness.state().state.loop_end, SR as u64, "the end stays");
}

#[test]
fn dragging_a_loop_end_on_the_ruler_leaves_the_playhead() {
    let mut harness = looping_app(0.0, 1.0);
    let from = ruler_pos(&harness, 1.0);
    drag(&mut harness, from, 50.0, |_| {});
    assert!(harness.state().state.loop_end > SR as u64, "the end moved");
    assert_eq!(
        harness.state().state.playhead_position,
        0,
        "the playhead stays"
    );
}

#[test]
fn alt_clicking_the_ruler_moves_a_loop_end_and_not_the_playhead() {
    let mut harness = looping_app(0.0, 1.0);
    let at = ruler_pos(&harness, 2.0);
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::ALT,
    };
    harness.input_mut().events.extend([
        egui::Event::ModifiersChanged(Modifiers::ALT),
        egui::Event::PointerMoved(at),
        button(true),
    ]);
    harness.run_steps(1);
    harness.input_mut().events.extend([
        button(false),
        egui::Event::ModifiersChanged(Modifiers::NONE),
    ]);
    harness.run_steps(2);
    assert_eq!(
        harness.state().state.loop_end,
        2 * SR as u64,
        "the end moved"
    );
    assert_eq!(
        harness.state().state.playhead_position,
        0,
        "the playhead stays"
    );
}

#[test]
fn an_element_grabbed_on_a_loop_edge_moves_the_edge_and_not_the_element() {
    let mut harness = drag_app(&[]);
    harness
        .state_mut()
        .engine
        .send(EngineMessage::SetLoopEnabled { enabled: true });
    harness
        .state_mut()
        .engine
        .send(EngineMessage::SetLoopRange {
            start: 0,
            end: 3 * S / 2,
        });
    // Element 1 (1 s to 2 s) selected, so it can be dragged; the loop ends inside it.
    harness.state_mut().state.select_element(1);
    harness.run_steps(3);
    let from = timeline_pos(&harness, 1.5, 40.0);
    drag(&mut harness, from, 30.0, |_| {});
    assert_eq!(
        harness.state().state.loop_end,
        18 * S / 10,
        "the edge moved"
    );
    assert_eq!(layout(&harness, 1).0, S, "the element stayed");
}

#[test]
fn an_alt_drag_keeps_setting_the_gain_after_its_clip_scrolls_out_of_view() {
    let mut harness = drag_app(&[]);
    let gain_db = |harness: &Harness<'_, App>| 20.0 * element(harness, 0).clips[0].gain.log10();
    let from = timeline_pos(&harness, 0.05, KICK_LANE);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::ALT,
    };
    harness.input_mut().events.extend([
        egui::Event::ModifiersChanged(Modifiers::ALT),
        egui::Event::PointerMoved(from),
        button(from, true),
    ]);
    harness.run_steps(1);
    let up = |harness: &mut Harness<'_, App>, px: f32| {
        harness
            .input_mut()
            .events
            .push(egui::Event::PointerMoved(from - egui::vec2(0.0, px)));
        harness.run_steps(1);
    };
    for step in 1..=5 {
        up(&mut harness, 5.0 * step as f32);
    }
    // The view moves on (as when it follows the playhead): the clip is out of sight.
    harness.state_mut().state.viewport.view_offset_samples = 10 * S as i64;
    harness.run_steps(1);
    up(&mut harness, 50.0);
    harness.input_mut().events.extend([
        button(from - egui::vec2(0.0, 50.0), false),
        egui::Event::ModifiersChanged(Modifiers::NONE),
    ]);
    harness.run_steps(3);
    assert!(
        (gain_db(&harness) - 10.0).abs() < 0.01,
        "{}",
        gain_db(&harness)
    );
}

#[test]
fn a_follow_with_more_than_two_points_keeps_them_through_other_edits() {
    let mut harness = harness(app());
    let mut effect = opentone_runtime::Effect::new(opentone_runtime::EffectKind::LowPass {
        cutoff_hz: 2000.0,
        q: 0.707,
    });
    let points = vec![(0.0, 200.0), (0.5, 8000.0), (1.0, 1000.0)];
    effect.follow.push(opentone_runtime::Follow {
        setting: "cutoff_hz".into(),
        parameter: "intensity".into(),
        points: points.clone(),
    });
    harness
        .state_mut()
        .engine
        .send(EngineMessage::SetLayerEffects {
            bank_id: 0,
            cue_id: 0,
            layer_id: 0,
            effects: vec![effect],
        });
    harness.state_mut().state.select_layer(0);
    harness.run_steps(3);
    // Switch the effect off: an edit that has nothing to do with the curve.
    click(&mut harness, "Low-pass");
    let effects = cue_of(&harness, 0).layers[0].effects.clone();
    assert!(!effects[0].enabled);
    assert_eq!(
        effects[0].follow[0].points, points,
        "the curve's middle point stays"
    );
}

#[test]
fn command_click_adds_an_element_to_the_selection_as_cmd_does_on_macos() {
    let mut harness = harness(app());
    harness.state_mut().state.select_element(0);
    harness.run_steps(2);
    // Cmd as egui reports it on a Mac: the command key, and not Ctrl.
    let mac_cmd = Modifiers {
        mac_cmd: true,
        command: true,
        ..Modifiers::NONE
    };
    let pos = timeline_pos(&harness, 1.5, 40.0); // on the Crossfade element
    harness.input_mut().events.extend([
        egui::Event::ModifiersChanged(mac_cmd),
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: mac_cmd,
        },
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: mac_cmd,
        },
    ]);
    harness.run_steps(2);
    harness
        .input_mut()
        .events
        .push(egui::Event::ModifiersChanged(Modifiers::NONE));
    harness.run_steps(1);
    let selected = opentone_core::handlers::commands::selected_elements(&harness.state().state);
    assert_eq!(selected, [0, 1], "both elements selected");
}

#[test]
fn a_rule_made_to_compare_a_parameter_reads_the_sessions_first() {
    let mut harness = harness(app());
    harness.state_mut().state.select_element(0);
    harness.run_steps(2);
    click(&mut harness, "Add rule");
    choose(&mut harness, "when", "Parameter");
    let rule = &rules(&harness)[0];
    assert_eq!(rule["predicate"]["kind"], "ExternalParamCmp");
    // The session has no parameter yet: the one the editor offers everywhere else.
    assert_eq!(rule["predicate"]["key"], "intensity");
}

#[test]
fn a_number_field_dragged_with_a_pause_undoes_in_one_step() {
    let mut harness = harness(app());
    harness.state_mut().state.select_element(1);
    harness.run_steps(3);
    let field = harness
        .get_by_role_and_label(egui::accesskit::Role::SpinButton, "Start")
        .rect()
        .center();
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    harness
        .input_mut()
        .events
        .extend([egui::Event::PointerMoved(field), button(field, true)]);
    harness.run_steps(1);
    // Right in steps, pausing longer than the engine joins edits in halfway.
    for step in 1..=10 {
        let pos = field + egui::vec2(3.0 * step as f32, 0.0);
        harness
            .input_mut()
            .events
            .push(egui::Event::PointerMoved(pos));
        harness.run_steps(1);
        if step == 5 {
            std::thread::sleep(std::time::Duration::from_millis(1100));
        }
    }
    let to = field + egui::vec2(30.0, 0.0);
    harness.input_mut().events.push(button(to, false));
    harness.run_steps(2);
    assert!(
        element(&harness, 1).start_time_samples > SR as u64,
        "the drag moved it"
    );
    press(&mut harness, Modifiers::COMMAND, Key::Z);
    assert_eq!(
        element(&harness, 1).start_time_samples,
        SR as u64,
        "one undo, the whole drag"
    );
}

#[test]
fn panels_can_be_embedded_into_arbitrary_host_uis_without_root_panels() {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(
            |ui, app: &mut App| {
                let ctx = ui.ctx().clone();
                opentone_ui::app::tick(&mut app.state, &mut app.engine, &ctx);
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.columns(3, |cols| {
                        opentone_ui::ui::bank_browser::BankBrowser::show_contents(
                            &mut app.state,
                            &mut app.engine,
                            &NoDialogs,
                            &mut cols[0],
                        );
                        opentone_ui::app::show_timeline_pane(
                            &mut app.state,
                            &mut app.engine,
                            &mut cols[1],
                        );
                        opentone_ui::ui::inspector::Inspector::show_contents(
                            &mut app.state,
                            &mut app.engine,
                            &mut cols[2],
                        );
                    });
                    ui.separator();
                    opentone_ui::ui::asset_browser::AssetBrowser::show_contents(
                        &mut app.state,
                        &mut app.engine,
                        &NoDialogs,
                        None,
                        ui,
                    );
                    opentone_ui::ui::status_panel::StatusPanel::show_contents(
                        &mut app.state,
                        &mut app.engine,
                        &NoDialogs,
                        ui,
                    );
                    opentone_ui::ui::game_panel::show_contents(&mut app.state, ui);
                });
                opentone_ui::app::show_overlays(&mut app.state, &mut app.engine, &NoDialogs, &ctx);
            },
            app(),
        );
    harness.run_steps(3);
    // Controls rendered inside host-managed columns reach the engine as usual.
    click(&mut harness, "New Bank");
    assert_eq!(harness.state().engine.session().banks.len(), 2);
}

#[test]
fn embedded_options_hide_standalone_controls_and_yield_save_shortcut() {
    use std::cell::Cell;
    struct CountingDialogs(Cell<usize>);
    impl opentone_core::dialogs::FileDialogs for CountingDialogs {
        fn pick_file(&self, _: &opentone_core::dialogs::FileRequest) -> Option<std::path::PathBuf> {
            self.0.set(self.0.get() + 1);
            None
        }
        fn pick_files(
            &self,
            _: &opentone_core::dialogs::FileRequest,
        ) -> Option<Vec<std::path::PathBuf>> {
            self.0.set(self.0.get() + 1);
            None
        }
        fn save_file(&self, _: &opentone_core::dialogs::FileRequest) -> Option<std::path::PathBuf> {
            self.0.set(self.0.get() + 1);
            None
        }
    }

    struct Embedded {
        app: App,
        dialogs: CountingDialogs,
        close_confirmed: bool,
    }

    let mut harness = Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .build_ui_state(
            |ui, host: &mut Embedded| {
                let ctx = ui.ctx().clone();
                opentone_ui::app::tick(&mut host.app.state, &mut host.app.engine, &ctx);
                opentone_ui::app::handle_shortcuts_with(
                    &mut host.app.state,
                    &mut host.app.engine,
                    &host.dialogs,
                    opentone_ui::app::ShortcutOptions::embedded(),
                    &ctx,
                );
                egui::CentralPanel::default().show(ui, |ui| {
                    opentone_ui::ui::status_panel::StatusPanel::show_contents_with(
                        &mut host.app.state,
                        &mut host.app.engine,
                        &host.dialogs,
                        opentone_ui::ui::status_panel::StatusOptions::embedded(),
                        ui,
                    );
                });
                let outcome = opentone_ui::app::show_overlays(
                    &mut host.app.state,
                    &mut host.app.engine,
                    &host.dialogs,
                    &ctx,
                );
                host.close_confirmed |= outcome.close_confirmed;
            },
            Embedded {
                app: app(),
                dialogs: CountingDialogs(Cell::new(0)),
                close_confirmed: false,
            },
        );
    harness.run_steps(3);

    // Standalone project & live-link buttons are omitted; Undo and Snap stay.
    assert!(harness.query_by_label("New Project").is_none());
    assert!(harness.query_by_label("Save").is_none());
    assert!(harness.query_by_label("Connect to Game…").is_none());
    harness.get_by_label("Undo");
    harness.get_by_label("Snap");

    // Ctrl+S does not invoke dialogs when `ShortcutOptions::embedded()` disables save,
    // while Space still toggles playback.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    harness.run_steps(2);
    assert_eq!(harness.state().dialogs.0.get(), 0);
    harness.key_press_modifiers(Modifiers::NONE, Key::Space);
    harness.run_steps(2);
    assert!(harness.state().app.engine.is_playing());

    // Unsaved close prompt reports `close_confirmed` without emitting ViewportCommand::Close.
    {
        let host = harness.state_mut();
        assert!(opentone_ui::ui::unsaved_prompt::should_intercept_close(
            &mut host.app.state,
            &host.app.engine,
            true,
        ));
    }
    harness.run_steps(2);
    harness.get_by_label("Don't Save").click();
    harness.run_steps(2);
    assert!(harness.state().close_confirmed);
    let commands = harness
        .output()
        .viewport_output
        .get(&egui::ViewportId::ROOT)
        .map(|v| v.commands.clone())
        .unwrap_or_default();
    assert!(!commands.contains(&egui::ViewportCommand::Close));
}

#[test]
fn an_embedded_editor_lets_go_of_its_theme_and_shows_its_shortcuts_on_question_mark() {
    use opentone_ui::ui::theme::{self, Theme};
    struct Host {
        editor: opentone_ui::AudioEditor,
        engine: AudioEngineHandle,
        _audio: opentone_runtime::AudioEngine,
    }
    let (engine, audio) = create_engine(SR, 2);
    let editor = opentone_ui::AudioEditor::with_config(
        SR,
        opentone_ui::EmbedConfig {
            theme: Some(Theme::windows95()),
            ..Default::default()
        },
    );
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .build_ui_state(
            |ui, host: &mut Host| {
                let ctx = ui.ctx().clone();
                host.editor.tick(&mut host.engine, &ctx);
                host.editor
                    .handle_shortcuts(&mut host.engine, &NoDialogs, &ctx);
                egui::CentralPanel::default().show(ui, |ui| {
                    host.editor.show_timeline(&mut host.engine, ui);
                });
                host.editor
                    .show_overlays(&mut host.engine, &NoDialogs, &ctx);
            },
            Host {
                editor,
                engine,
                _audio: audio,
            },
        );
    harness.run_steps(2);
    assert_eq!(theme::of(&harness.ctx), Theme::windows95());

    harness.state_mut().editor.config_mut().theme = None;
    harness.run_steps(2);
    let from_host = Theme::from_visuals(&harness.ctx.global_style().visuals);
    assert_eq!(theme::of(&harness.ctx), from_host, "the host's look again");

    harness.key_press_modifiers(Modifiers::SHIFT, Key::Questionmark);
    harness.run_steps(3);
    assert!(harness.state().editor.state().shortcuts_open);
    harness.get_by_label("Set its gain");
}

#[test]
fn custom_context_theme_controls_timeline_painting() {
    let mut custom = opentone_ui::ui::theme::Theme::windows95();
    custom.timeline_bg = egui::Color32::from_rgb(12, 34, 56);
    let expected = custom.timeline_bg;
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .build_ui_state(
            move |ui, app: &mut App| {
                opentone_ui::ui::theme::set(ui.ctx(), custom.clone());
                draw_ui(&mut app.state, &mut app.engine, &NoDialogs, ui);
            },
            app(),
        );
    harness.run_steps(3);
    let painted_custom_bg = harness.output().shapes.iter().any(|s| {
        matches!(
            &s.shape,
            egui::epaint::Shape::Rect(rect) if rect.fill == expected
        )
    });
    assert!(
        painted_custom_bg,
        "timeline painted with the host's custom Theme"
    );
}

#[test]
fn audio_editor_facade_drives_embedded_panes_and_host_project_lifecycle() {
    let dir = temp_dir("embed_facade");
    let asset_root = dir.join("assets");
    std::fs::create_dir_all(&asset_root).unwrap();
    let wav = asset_root.join("lead.wav");
    write_wav(&wav);

    struct Host {
        editor: opentone_ui::AudioEditor,
        engine: AudioEngineHandle,
        _audio: opentone_runtime::AudioEngine,
    }

    let (engine, audio) = create_engine(SR, 2);
    let editor = opentone_ui::AudioEditor::with_config(
        SR,
        opentone_ui::EmbedConfig {
            asset_root: Some(asset_root.clone()),
            ..Default::default()
        },
    );
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(
            |ui, host: &mut Host| {
                let ctx = ui.ctx().clone();
                host.editor.tick(&mut host.engine, &ctx);
                host.editor
                    .handle_shortcuts(&mut host.engine, &NoDialogs, &ctx);
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.columns(3, |cols| {
                        host.editor
                            .show_banks(&mut host.engine, &NoDialogs, &mut cols[0]);
                        host.editor.show_timeline(&mut host.engine, &mut cols[1]);
                        host.editor.show_inspector(&mut host.engine, &mut cols[2]);
                    });
                    ui.separator();
                    host.editor.show_assets(&mut host.engine, &NoDialogs, ui);
                    host.editor.show_status(&mut host.engine, &NoDialogs, ui);
                    host.editor.show_game_panel(ui);
                });
                host.editor
                    .show_overlays(&mut host.engine, &NoDialogs, &ctx);
            },
            Host {
                editor,
                engine,
                _audio: audio,
            },
        );
    harness.run_steps(3);

    // Edit via embedded Banks pane and route a dropped WAV file into the facade.
    harness.get_by_label("New Bank").click();
    harness.run_steps(3);
    {
        let host = harness.state_mut();
        host.editor
            .import_dropped_files(&mut host.engine, [wav.clone()], None);
        assert!(host.editor.is_modified(&host.engine));
        assert_eq!(host.editor.tab_title(&host.engine), "Untitled*");
    }

    // Snapshot with relative asset root, mark saved, then reload into a clean session.
    let snapshot = {
        let host = harness.state_mut();
        let snap = host.editor.snapshot_project().expect("session loaded");
        assert_eq!(snap.assets[0].path, "lead.wav");
        host.editor.mark_saved(&mut host.engine);
        assert!(!host.editor.is_modified(&host.engine));
        assert_eq!(host.editor.tab_title(&host.engine), "Untitled");
        snap
    };

    {
        let host = harness.state_mut();
        host.editor.new_project(&mut host.engine);
    }
    harness.run_steps(2);
    assert_eq!(harness.state().engine.session().banks.len(), 1);

    {
        let host = harness.state_mut();
        let warnings = host.editor.load_project(&mut host.engine, snapshot);
        assert!(warnings.is_empty(), "{warnings:#?}");
    }
    harness.run_steps(2);
    assert_eq!(harness.state().engine.session().banks.len(), 2);
    assert_eq!(
        harness.state().editor.state().imported_assets,
        vec![wav.to_string_lossy().into_owned()]
    );
    let _ = std::fs::remove_dir_all(&dir);
}
