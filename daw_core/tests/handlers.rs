//! The editor's rules, tested through `handlers/` with no window: the edits a panel asks
//! for, made on a real engine, and what the session holds afterwards. `tests/ui.rs` checks
//! that the panels' controls reach these.

use opentone_core::dialogs::NoDialogs;
use std::sync::Arc;

use opentone_core::handlers::commands;
use opentone_core::handlers::drag_drop::{DragDropHandler, plan_clip_drop};
use opentone_core::handlers::engine_events::handle_engine_events;
use opentone_core::state::{ClipDragState, DawState, ElementDragState, ElementResizeState};
use opentone_core::utils::coordinates::ElementEdge;
use opentone_core::utils::geometry::{Pos, Rect, Vec2, pos, vec2};
use opentone_runtime::{
    AudioData, AudioEngineHandle, Clip, Element, ElementType, EngineMessage, create_engine,
};

const SR: u32 = 48_000;
/// One second in samples.
const S: u64 = SR as u64;

/// The editor without its window: its state and the engine, kept in step by [`Self::sync`]
/// as a frame of the editor keeps them.
struct Editor {
    state: DawState,
    engine: AudioEngineHandle,
    _audio: opentone_runtime::AudioEngine,
}

fn clip(name: &str) -> Clip {
    let data = AudioData::new(name, format!("/audio/{name}"), SR, vec![vec![0.5; 4800]]).unwrap();
    Clip::new(Arc::new(data), 0)
}

/// The fixture `tests/ui.rs` uses: one track holding a Conditional element (id 0, 0 s to
/// 1 s, clips "kick.wav" and "snare.wav", ids 0 and 1, 0.1 s each) and a Crossfade element
/// (id 1, 1 s to 2 s). Snapping is off and the timeline is drawn from the window's corner
/// at 100 px a second, so 1 px is 480 samples.
fn editor() -> Editor {
    let (mut engine, audio) = create_engine(SR, 2);
    engine.send(EngineMessage::AddLayerToCue {
        bank_id: 0,
        cue_id: 0,
    });
    for (element_type, start) in [(ElementType::Conditional, 0), (ElementType::Crossfade, S)] {
        engine.send(EngineMessage::AddElementToCue {
            bank_id: 0,
            cue_id: 0,
            layer_id: 0,
            element_type,
            name: format!("{element_type:?}"),
            start_time_samples: start,
            duration_samples: S,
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
    let mut editor = Editor {
        state: DawState::new(SR),
        engine,
        _audio: audio,
    };
    editor.state.snap_enabled = false;
    editor.state.viewport.timeline_rect = lanes();
    editor.sync();
    editor
}

/// Wait longer than the engine joins edits of one thing in (a second), so steps of a drag
/// either side of the wait make one undo step only if the drag joins them itself.
fn past_undo_merge() {
    std::thread::sleep(std::time::Duration::from_millis(1100));
}

/// Where the timeline is drawn in [`editor`].
fn lanes() -> Rect {
    Rect::from_min_size(pos(0.0, 0.0), vec2(2000.0, 600.0))
}

impl Editor {
    /// Take in what the engine reports, as each frame does; edits sent after this start
    /// an undo step of their own.
    fn sync(&mut self) {
        handle_engine_events(&mut self.state, &mut self.engine);
    }

    fn send(&mut self, message: EngineMessage) {
        self.engine.send(message);
        self.sync();
    }

    fn undo(&mut self) {
        self.send(EngineMessage::Undo);
    }

    fn element(&self, id: u64) -> Element {
        self.engine
            .session()
            .get_bank(0)
            .unwrap()
            .get_cue(0)
            .unwrap()
            .layers
            .iter()
            .flat_map(|l| l.elements.iter())
            .find(|e| e.id == id)
            .cloned()
            .unwrap()
    }

    /// The elements of track 0 as (name, start in seconds), in order.
    fn track(&self) -> Vec<(String, f64)> {
        self.engine
            .session()
            .get_bank(0)
            .unwrap()
            .get_cue(0)
            .unwrap()
            .layers[0]
            .elements
            .iter()
            .map(|e| (e.name.clone(), e.start_time_samples as f64 / S as f64))
            .collect()
    }

    /// (start, duration) of an element and the offsets of its clips by ID.
    fn layout(&self, element_id: u64) -> (u64, u64, Vec<(u64, u64)>) {
        let e = self.element(element_id);
        let mut clips: Vec<_> = e
            .clips
            .iter()
            .map(|c| (c.id, c.element_offset_samples))
            .collect();
        clips.sort();
        (e.start_time_samples, e.duration_samples, clips)
    }

    /// The window position `seconds` into the cue, `y` pixels into track `track`.
    fn at(&self, seconds: f64, track: usize, y: f32) -> Pos {
        let config = &self.state.config;
        pos(
            seconds as f32 * self.state.viewport.zoom,
            config.ruler_height + track as f32 * config.track_height + y,
        )
    }

    /// Drop clip `clip_id`, dragged by its top-left corner, at `seconds` on track 0.
    fn drop_clip(&mut self, clip_id: u64, seconds: f64) {
        self.state.select_clip(clip_id);
        self.state.interaction.dragging_clip = Some(ClipDragState {
            clip_id,
            offset: Vec2::ZERO,
            lane: 0,
            total_lanes: 1,
        });
        let at = self.at(seconds, 0, 2.0);
        DragDropHandler::complete_clip_drag(&mut self.state, &mut self.engine, at, lanes());
        self.sync();
    }
}

// ---------- Dropping a dragged clip ----------

#[test]
fn a_clip_dropped_inside_its_element_moves_there() {
    let mut ed = editor();
    ed.drop_clip(0, 0.3);
    assert_eq!(ed.layout(0), (0, S, vec![(0, 3 * S / 10), (1, 0)]));
}

#[test]
fn a_clip_dropped_at_its_element_s_start_stays_out_of_the_one_ending_there() {
    let mut ed = editor();
    // The Crossfade element (1 s to 2 s) starts where the Conditional one ends.
    ed.send(EngineMessage::AddClip {
        bank_id: 0,
        cue_id: 0,
        element_id: 1,
        clip: clip("pad.wav"),
    });
    ed.drop_clip(2, 1.0);
    assert_eq!(ed.layout(1), (S, S, vec![(2, 0)]));
    assert_eq!(ed.layout(0).2.len(), 2, "the Conditional's own two clips");
}

#[test]
fn a_clip_pulled_a_little_past_the_edge_stops_there() {
    let mut ed = editor();
    ed.send(move_element(1, 3 * S, S));
    // Its end 0.05 s (5 px) past the element's end: inside the 12 px magnet.
    ed.drop_clip(0, 0.95);
    assert_eq!(ed.layout(0), (0, S, vec![(0, 9 * S / 10), (1, 0)]));
}

#[test]
fn a_clip_pulled_further_stretches_its_element_in_one_undo_step() {
    let mut ed = editor();
    ed.send(move_element(1, 3 * S, S));
    ed.send(place_clip(0, 85 * S / 100));
    let planned = plan_clip_drop(&ed.state, 0, ed.at(1.25, 0, 2.0), lanes()).unwrap();
    let stretch = planned.stretch.expect("the drop stretches the element");
    assert_eq!((stretch.start, stretch.duration), (0, 135 * S / 100));
    ed.drop_clip(0, 1.25);
    assert_eq!(
        ed.layout(0),
        (0, 135 * S / 100, vec![(0, 125 * S / 100), (1, 0)])
    );
    ed.undo();
    assert_eq!(ed.layout(0), (0, S, vec![(0, 85 * S / 100), (1, 0)]));
}

#[test]
fn a_stretch_stops_at_the_next_element() {
    let mut ed = editor();
    ed.send(move_element(1, 12 * S / 10, S));
    // To 1.15 s to 1.25 s: its start still in its own element, its end past element 1's start.
    ed.drop_clip(0, 1.15);
    assert_eq!(
        ed.layout(0),
        (0, 12 * S / 10, vec![(0, 11 * S / 10), (1, 0)])
    );
}

#[test]
fn stretching_the_left_edge_keeps_the_other_clips_in_place() {
    let mut ed = editor();
    ed.send(move_element(1, 3 * S, S));
    ed.send(move_element(0, S, S));
    ed.drop_clip(1, 0.7);
    // The element now starts at 0.7 s; the kick moved 0.3 s later in it, so it is still at 1 s.
    assert_eq!(
        ed.layout(0),
        (7 * S / 10, 13 * S / 10, vec![(0, 3 * S / 10), (1, 0)])
    );
}

#[test]
fn a_clip_dropped_on_another_element_moves_into_it() {
    let mut ed = editor();
    ed.drop_clip(0, 1.5);
    assert_eq!(ed.layout(0).2, vec![(1, 0)]);
    assert_eq!(ed.layout(1).2, vec![(0, S / 2)]);
}

// ---------- Moving and resizing elements ----------

#[test]
fn a_dragged_element_moves_exactly_as_far_as_the_pointer() {
    let mut ed = editor();
    ed.state.select_element(1);
    // Taken 20 px into it and let go 50 px further on.
    ed.state.interaction.dragging_element = Some(ElementDragState {
        element_id: 1,
        offset: vec2(20.0, 2.0),
        original_layer_id: 0,
    });
    let to = ed.at(1.7, 0, 4.0);
    DragDropHandler::complete_element_drag(&mut ed.state, &mut ed.engine, to, lanes());
    ed.sync();
    assert_eq!(ed.layout(1).0, 15 * S / 10);
}

#[test]
fn a_left_edge_dragged_past_the_right_clamps_at_the_shortest_element() {
    let mut ed = editor();
    ed.state.select_element(1);
    ed.state.interaction.resizing_element = Some(ElementResizeState {
        element_id: 1,
        edge: ElementEdge::Left,
        original_start_samples: S,
        original_duration_samples: S,
    });
    let to = ed.at(4.0, 0, 4.0);
    DragDropHandler::complete_element_resize(&mut ed.state, &mut ed.engine, to, lanes());
    ed.sync();
    let shortest =
        (opentone_core::handlers::cue_edits::MIN_ELEMENT_SECONDS * SR as f64).round() as u64;
    let (start, duration, _) = ed.layout(1);
    assert_eq!(
        (start + duration, duration),
        (2 * S, shortest),
        "the right edge stays"
    );
}

#[test]
fn drags_let_go_where_they_began_change_nothing() {
    let mut ed = editor();
    // Something to redo: an edit recorded would forget it.
    ed.send(EngineMessage::RenameElementInCue {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
        new_name: "Renamed".into(),
    });
    ed.undo();
    opentone_core::handlers::project::mark_saved(&mut ed.state, &mut ed.engine);
    ed.sync();
    ed.state.select_element(1);
    ed.state.interaction.dragging_element = Some(ElementDragState {
        element_id: 1,
        offset: vec2(20.0, 2.0),
        original_layer_id: 0,
    });
    let to = ed.at(1.2, 0, 4.0);
    DragDropHandler::complete_element_drag(&mut ed.state, &mut ed.engine, to, lanes());
    ed.state.interaction.resizing_element = Some(ElementResizeState {
        element_id: 1,
        edge: ElementEdge::Right,
        original_start_samples: S,
        original_duration_samples: S,
    });
    let to = ed.at(2.0, 0, 4.0);
    DragDropHandler::complete_element_resize(&mut ed.state, &mut ed.engine, to, lanes());
    ed.drop_clip(0, 0.0);
    ed.sync();
    assert_eq!(ed.layout(1), (S, S, vec![]));
    assert!(!ed.is_modified(), "nothing to save");
    assert!(ed.engine.can_redo(), "no edit recorded");
}

#[test]
fn a_drag_of_an_element_gone_meanwhile_moves_nothing() {
    let mut ed = editor();
    opentone_core::handlers::project::mark_saved(&mut ed.state, &mut ed.engine);
    ed.sync();
    select_both(&mut ed);
    // Element 7 is not there (deleted while dragged, say).
    ed.state.interaction.dragging_element = Some(ElementDragState {
        element_id: 7,
        offset: vec2(0.0, 2.0),
        original_layer_id: 0,
    });
    let to = ed.at(3.0, 0, 4.0);
    DragDropHandler::complete_element_drag(&mut ed.state, &mut ed.engine, to, lanes());
    ed.state.interaction.resizing_element = Some(ElementResizeState {
        element_id: 7,
        edge: ElementEdge::Right,
        original_start_samples: S,
        original_duration_samples: S,
    });
    DragDropHandler::complete_element_resize(&mut ed.state, &mut ed.engine, to, lanes());
    ed.sync();
    assert_eq!((ed.layout(0).0, ed.layout(1).0), (0, S));
    assert!(!ed.is_modified());
}

#[test]
fn elements_dragged_together_undo_together() {
    let mut ed = editor();
    select_both(&mut ed);
    ed.state.interaction.dragging_element = Some(ElementDragState {
        element_id: 0,
        offset: vec2(0.0, 2.0),
        original_layer_id: 0,
    });
    let to = ed.at(3.0, 0, 4.0);
    DragDropHandler::complete_element_drag(&mut ed.state, &mut ed.engine, to, lanes());
    ed.sync();
    assert_eq!((ed.layout(0).0, ed.layout(1).0), (3 * S, 4 * S));
    ed.undo();
    assert_eq!((ed.layout(0).0, ed.layout(1).0), (0, S));
}

// ---------- Delete, duplicate, quantize ----------

#[test]
fn deleting_what_a_drag_holds_ends_the_drag() {
    let mut ed = editor();
    let clip_id = ed.element(0).clips[0].id;
    // Alt-dragging a clip's gain, then Delete.
    ed.state.selection.selected_clip_id = Some(clip_id);
    ed.state.interaction.gain_drag = Some(opentone_core::state::GainDragState {
        clip_id,
        start_db: 0.0,
        db: -6.0,
        sent_db: None,
    });
    commands::delete_selection(&mut ed.state, &mut ed.engine);
    assert!(ed.state.interaction.is_idle(), "clip deleted");

    // Dragging an element, then its track deleted.
    ed.state.interaction.dragging_element = Some(ElementDragState {
        element_id: 1,
        offset: vec2(0.0, 2.0),
        original_layer_id: 0,
    });
    commands::delete_track(&mut ed.state, &mut ed.engine, 0);
    assert!(ed.state.interaction.is_idle(), "track deleted");
}

fn select_both(ed: &mut Editor) {
    use opentone_core::handlers::selection::SelectionHandler;
    SelectionHandler::select_element_with_modifiers(&mut ed.state, 0, false);
    SelectionHandler::select_element_with_modifiers(&mut ed.state, 1, true);
}

#[test]
fn deleting_a_clip_leaves_its_element_and_elements_go_in_one_undo_step() {
    let mut ed = editor();
    ed.state.select_clip(0);
    commands::delete_selection(&mut ed.state, &mut ed.engine);
    ed.sync();
    let clips: Vec<String> = ed
        .element(0)
        .clips
        .iter()
        .map(|c| c.asset_id.clone())
        .collect();
    assert_eq!(clips, ["/audio/snare.wav"], "only the clip goes");

    select_both(&mut ed);
    commands::delete_selection(&mut ed.state, &mut ed.engine);
    ed.sync();
    assert!(ed.track().is_empty());
    assert_eq!(ed.state.selection.selected_element_id, None);
    ed.undo();
    assert_eq!(ed.track().len(), 2, "both come back with one undo");
}

#[test]
fn a_clip_selected_after_elements_is_what_delete_takes() {
    let mut ed = editor();
    select_both(&mut ed);
    ed.state.select_clip(1);
    commands::delete_selection(&mut ed.state, &mut ed.engine);
    ed.sync();
    assert_eq!(ed.track().len(), 2, "the elements stay");
    assert_eq!(ed.element(0).clips.len(), 1, "the clip goes");
}

#[test]
fn duplicates_go_after_the_selection() {
    let mut ed = editor();
    select_both(&mut ed);
    commands::duplicate_selection(&ed.state, &mut ed.engine, false);
    ed.sync();
    assert_eq!(
        ed.track(),
        [
            ("Conditional".into(), 0.0),
            ("Crossfade".into(), 1.0),
            ("Conditional Copy".into(), 2.0),
            ("Crossfade Copy".into(), 3.0)
        ],
        "the copies follow, spaced as the originals"
    );
}

#[test]
fn quantize_snaps_clips_where_they_sit_on_the_timeline() {
    let mut ed = editor();
    let ms = |ms: u64| S * ms / 1000;
    // Element 1 off the 100 ms grid at 1.04 s, holding a clip 0.22 s in (at 1.26 s).
    ed.send(move_element(1, ms(1040), S));
    let mut late = clip("late.wav");
    late.element_offset_samples = ms(220);
    ed.send(EngineMessage::AddClip {
        bank_id: 0,
        cue_id: 0,
        element_id: 1,
        clip: late,
    });
    ed.state.select_element(1);
    commands::quantize_selection(&mut ed.state, &mut ed.engine);
    ed.sync();
    let quantized = ed.element(1);
    assert_eq!(quantized.start_time_samples, ms(1000));
    // The clip lands on 1.3 s, 0.3 s into the element that now starts at 1 s.
    assert_eq!(quantized.clips[0].element_offset_samples, ms(300));
}

#[test]
fn setting_the_type_changes_every_selected_element() {
    let mut ed = editor();
    select_both(&mut ed);
    commands::set_selection_type(&ed.state, &mut ed.engine, ElementType::Random);
    ed.sync();
    assert_eq!(ed.element(0).element_type, ElementType::Random);
    assert_eq!(ed.element(1).element_type, ElementType::Random);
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

impl Editor {
    /// The current cue's loop as the engine has it: (on, start, end).
    fn engine_loop(&self) -> (bool, u64, u64) {
        let cue = self
            .engine
            .session()
            .get_bank(0)
            .unwrap()
            .get_cue(0)
            .unwrap();
        (cue.loop_enabled, cue.loop_start, cue.loop_end)
    }
}

// ---------- The loop ----------

#[test]
fn a_loop_end_set_on_its_own_makes_a_four_second_loop() {
    use commands::LoopEnd;
    let mut ed = editor();
    commands::set_loop_end(&mut ed.state, &mut ed.engine, LoopEnd::Start, 2 * S);
    ed.sync();
    assert_eq!(ed.engine_loop(), (true, 2 * S, 6 * S));
    commands::set_loop_end(&mut ed.state, &mut ed.engine, LoopEnd::End, 3 * S);
    ed.sync();
    assert_eq!(ed.engine_loop(), (true, 2 * S, 3 * S));
    assert_eq!(ed.state.playhead_position, 0, "the playhead stays");
}

#[test]
fn a_loop_drawn_backwards_is_one_undo_step_with_its_switch() {
    let mut ed = editor();
    let before = ed.engine_loop();
    commands::set_loop_range(&mut ed.state, &mut ed.engine, 3 * S, 3 * S / 2);
    ed.sync();
    assert_eq!(ed.engine_loop(), (true, 3 * S / 2, 3 * S));
    ed.undo();
    assert_eq!(ed.engine_loop(), before);
}

#[test]
fn the_loop_is_set_to_the_selection() {
    let mut ed = editor();
    select_both(&mut ed);
    commands::loop_selection(&mut ed.state, &mut ed.engine);
    ed.sync();
    assert_eq!(ed.engine_loop(), (true, 0, 2 * S));
}

#[test]
fn the_loop_switched_on_with_no_range_loops_four_seconds() {
    let mut ed = editor();
    commands::toggle_loop(&mut ed.state, &mut ed.engine);
    ed.sync();
    assert_eq!(ed.engine_loop(), (true, 0, 4 * S));
    commands::toggle_loop(&mut ed.state, &mut ed.engine);
    ed.sync();
    assert!(!ed.engine_loop().0);
}

#[test]
fn a_typed_loop_end_before_its_start_goes_half_a_second_after() {
    use commands::LoopEnd;
    let mut ed = editor();
    commands::set_loop_range(&mut ed.state, &mut ed.engine, S, 2 * S);
    commands::set_loop_end_seconds(&mut ed.state, &mut ed.engine, LoopEnd::Start, 3.0, false);
    ed.sync();
    assert_eq!(ed.engine_loop(), (true, 3 * S, 3 * S + S / 2));
    commands::set_loop_end_seconds(&mut ed.state, &mut ed.engine, LoopEnd::End, 1.0, false);
    ed.sync();
    assert_eq!(ed.engine_loop(), (true, 3 * S, 3 * S + S / 2));
}

#[test]
fn the_editor_shows_the_shortest_loop_the_engine_plays() {
    let mut ed = editor();
    commands::set_loop_range(&mut ed.state, &mut ed.engine, S, 2 * S);
    ed.sync();
    // A drag on the ruler pulls the end to one sample after the start.
    ed.state.loop_end = S + 1;
    commands::send_loop_range(&mut ed.state, &mut ed.engine);
    ed.sync();
    let ten_ms = S / 100;
    assert_eq!(ed.engine_loop(), (true, S, S + ten_ms));
    assert_eq!((ed.state.loop_start, ed.state.loop_end), (S, S + ten_ms));
}

// ---------- Copy, cut and paste ----------

#[test]
fn a_paste_in_the_way_moves_later_and_a_cut_pastes_where_asked() {
    let mut ed = editor();
    ed.state.select_element(1);
    commands::copy_selection(&mut ed.state, &ed.engine);
    // At 0.5 s both elements are in the way, so it goes after them.
    commands::paste(&mut ed.state, &mut ed.engine, None, S / 2, false);
    ed.sync();
    let starts: Vec<f64> = ed.track().iter().map(|e| e.1).collect();
    assert_eq!(starts, [0.0, 1.0, 2.0]);
    let message = ed.state.status_message.clone().unwrap();
    assert!(message.ends_with("(moved later to fit)"), "{message}");

    // The copy pasted is selected: cut it and paste it at 4 s on the first track.
    commands::cut_selection(&mut ed.state, &mut ed.engine);
    ed.sync();
    assert_eq!(ed.track().len(), 2, "cut");
    commands::paste(&mut ed.state, &mut ed.engine, Some(0), 4 * S, false);
    ed.sync();
    assert_eq!(ed.track()[2], ("Crossfade".into(), 4.0));
}

#[test]
fn a_paste_into_an_empty_cue_adds_its_track_in_one_undo_step() {
    let mut ed = editor();
    select_both(&mut ed);
    commands::copy_selection(&mut ed.state, &ed.engine);
    ed.send(EngineMessage::CreateCue {
        bank_id: 0,
        name: "Empty".into(),
    });
    opentone_core::handlers::banks::show_cue(&mut ed.state, &mut ed.engine, 0, Some(1));
    ed.sync();
    commands::paste(&mut ed.state, &mut ed.engine, None, 2 * S, false);
    ed.sync();
    let cue = ed
        .engine
        .session()
        .get_bank(0)
        .unwrap()
        .get_cue(1)
        .unwrap()
        .clone();
    let pasted: Vec<(String, u64, usize)> = cue.layers[0]
        .elements
        .iter()
        .map(|e| (e.name.clone(), e.start_time_samples, e.clips.len()))
        .collect();
    assert_eq!(
        pasted,
        [
            ("Conditional".to_string(), 2 * S, 2),
            ("Crossfade".to_string(), 3 * S, 0)
        ]
    );
    ed.undo();
    let cue = ed
        .engine
        .session()
        .get_bank(0)
        .unwrap()
        .get_cue(1)
        .unwrap()
        .clone();
    assert!(cue.layers.is_empty(), "the track goes with the elements");
}

#[test]
fn a_linked_paste_shares_contents_until_unlinked() {
    let mut ed = editor();
    ed.state.select_element(0);
    commands::copy_selection(&mut ed.state, &ed.engine);
    commands::paste(&mut ed.state, &mut ed.engine, None, 0, true);
    ed.sync();
    let link = ed.element(0).link;
    assert!(link.is_some() && ed.element(2).link == link);
    ed.send(EngineMessage::AddClip {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
        clip: clip("hat.wav"),
    });
    assert_eq!(
        ed.element(2).clips.len(),
        3,
        "a clip added to one is in both"
    );

    opentone_core::handlers::cue_edits::CueEdits::new(&mut ed.engine, 0, 0).unlink_element(2);
    ed.sync();
    assert_eq!((ed.element(2).link, ed.element(0).link), (None, None));
}

#[test]
fn what_was_copied_from_a_closed_project_pastes_unlinked() {
    let mut ed = editor();
    ed.state.select_element(0);
    commands::copy_selection(&mut ed.state, &ed.engine);
    opentone_core::handlers::project::new_project(&mut ed.state, &mut ed.engine);
    ed.sync();
    // An unrelated element with the copied one's ID.
    ed.send(EngineMessage::AddLayerToCue {
        bank_id: 0,
        cue_id: 0,
    });
    ed.send(EngineMessage::AddElementToCue {
        bank_id: 0,
        cue_id: 0,
        layer_id: 0,
        element_type: ElementType::Sequential,
        name: "Other".into(),
        start_time_samples: 0,
        duration_samples: S,
    });
    ed.state.current_bank_id = Some(0);
    ed.state.current_cue_id = Some(0);
    commands::paste(&mut ed.state, &mut ed.engine, None, 0, true);
    ed.sync();
    let pasted = ed.element(1);
    assert_eq!(
        (pasted.name.as_str(), pasted.clips.len()),
        ("Conditional", 2)
    );
    assert_eq!(pasted.link, None);
    assert_eq!(
        (ed.element(0).name.as_str(), ed.element(0).link),
        ("Other", None)
    );
}

// ---------- Files dropped from the file manager ----------

/// A new, empty directory for a test's files.
fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("opentone_handlers_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A mono WAV of `seconds` of silence at the editor's rate, at `path`.
fn write_wav(path: &std::path::Path, seconds: f64) -> String {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: SR,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec).unwrap();
    for _ in 0..(seconds * SR as f64) as usize {
        writer.write_sample(0i16).unwrap();
    }
    writer.finalize().unwrap();
    path.to_string_lossy().into_owned()
}

#[test]
fn files_dropped_on_a_track_are_placed_one_after_another_in_one_undo_step() {
    let dir = temp_dir("on_track");
    let files = [
        write_wav(&dir.join("a.wav"), 0.5),
        write_wav(&dir.join("b.wav"), 0.5),
    ];
    let mut ed = editor();
    let at = ed.at(3.0, 0, 40.0);
    let placed = opentone_core::handlers::drag_drop::place_dropped_files(
        &mut ed.state,
        &mut ed.engine,
        at,
        &files,
    );
    ed.sync();
    assert_eq!(
        placed.as_deref(),
        Some("placed 2 files on Layer 0 from 00:03.00")
    );
    let tail: Vec<(String, f64)> = ed.track()[2..].to_vec();
    assert_eq!(
        tail,
        [("a.wav Element".into(), 3.0), ("b.wav Element".into(), 3.5)]
    );
    ed.undo();
    assert_eq!(ed.track().len(), 2, "one undo step");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The track's elements from `from` on, each with the names of its clips.
fn elements_with_clips(ed: &Editor, from: usize) -> Vec<(String, Vec<String>)> {
    ed.engine
        .session()
        .get_bank(0)
        .unwrap()
        .get_cue(0)
        .unwrap()
        .layers[0]
        .elements[from..]
        .iter()
        .map(|e| {
            let clips = e.clips.iter().map(|c| c.name.clone()).collect();
            (e.name.clone(), clips)
        })
        .collect()
}

#[test]
fn assets_dropped_on_a_track_together_each_go_into_their_own_element() {
    let dir = temp_dir("own_element");
    let files = [
        write_wav(&dir.join("a.wav"), 0.5),
        write_wav(&dir.join("b.wav"), 0.5),
    ];
    let mut ed = editor();
    // Both before the engine reports either element.
    for (file, seconds) in files.iter().zip([3.0, 5.0]) {
        let at = ed.at(seconds, 0, 40.0);
        DragDropHandler::handle_asset_drop(&mut ed.state, &mut ed.engine, file, at, lanes());
    }
    ed.wait_for_load();
    assert_eq!(
        elements_with_clips(&ed, 2),
        [
            ("a.wav Element".to_string(), vec!["a.wav".to_string()]),
            ("b.wav Element".to_string(), vec!["b.wav".to_string()]),
        ]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_drop_waiting_for_its_element_is_given_up_by_undo() {
    let dir = temp_dir("drop_undone");
    let file = write_wav(&dir.join("a.wav"), 0.5);
    let mut ed = editor();
    // Dropped on empty track space: its element comes first, then its clip.
    let at = ed.at(3.0, 0, 40.0);
    DragDropHandler::handle_asset_drop(&mut ed.state, &mut ed.engine, &file, at, lanes());
    commands::step_history(&mut ed.state, &mut ed.engine, true);
    ed.sync();
    assert!(ed.state.pending_drops.is_empty(), "given up");
    // An element made later is not taken for the drop's.
    ed.send(EngineMessage::AddElementToCue {
        bank_id: 0,
        cue_id: 0,
        layer_id: 0,
        element_type: ElementType::Sequential,
        name: "Later".into(),
        start_time_samples: 5 * S,
        duration_samples: S,
    });
    ed.wait_for_load();
    assert_eq!(elements_with_clips(&ed, 2), [("Later".to_string(), vec![])]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_drop_whose_track_is_deleted_is_given_up() {
    let dir = temp_dir("drop_track_gone");
    let file = write_wav(&dir.join("a.wav"), 0.5);
    let mut ed = editor();
    let at = ed.at(3.0, 0, 40.0);
    DragDropHandler::handle_asset_drop(&mut ed.state, &mut ed.engine, &file, at, lanes());
    ed.send(EngineMessage::DeleteLayer {
        bank_id: 0,
        cue_id: 0,
        layer_id: 0,
    });
    ed.sync();
    assert!(ed.state.pending_drops.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn files_dropped_on_an_element_become_its_clips_where_dropped() {
    let dir = temp_dir("on_element");
    let files = [
        write_wav(&dir.join("a.wav"), 0.25),
        write_wav(&dir.join("b.wav"), 0.25),
    ];
    let mut ed = editor();
    let at = ed.at(0.5, 0, 40.0);
    opentone_core::handlers::drag_drop::place_dropped_files(
        &mut ed.state,
        &mut ed.engine,
        at,
        &files,
    );
    ed.sync();
    let clips: Vec<(String, u64)> = ed
        .element(0)
        .clips
        .iter()
        .map(|c| (c.name.clone(), c.element_offset_samples))
        .collect();
    assert_eq!(
        clips,
        [
            ("kick.wav".to_string(), 0),
            ("snare.wav".to_string(), 0),
            ("a.wav".to_string(), S / 2),
            ("b.wav".to_string(), S / 2)
        ]
    );
    ed.undo();
    assert_eq!(ed.element(0).clips.len(), 2, "one undo step");
    // On the ruler, not a track: nothing is placed.
    let ruler = pos(100.0, 5.0);
    let placed = opentone_core::handlers::drag_drop::place_dropped_files(
        &mut ed.state,
        &mut ed.engine,
        ruler,
        &files,
    );
    assert_eq!(placed, None);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- Dragging on the ruler, and Alt+dragging a clip's gain ----------

#[test]
fn a_marker_dragged_along_the_ruler_is_one_undo_step() {
    use opentone_core::handlers::mark_drag::{self, MarkDrag};
    let mut ed = editor();
    ed.send(EngineMessage::AddMarker {
        bank_id: 0,
        cue_id: 0,
        name: "exit".into(),
        position: S / 2,
    });
    let marker = |ed: &Editor| {
        ed.engine
            .session()
            .get_bank(0)
            .unwrap()
            .get_cue(0)
            .unwrap()
            .markers[0]
            .clone()
    };
    ed.state.interaction.mark_drag = Some(MarkDrag::Marker {
        id: marker(&ed).id,
        name: "exit".into(),
        from: S / 2,
        sent: None,
    });
    // Each step a frame of its own.
    for delta in [S / 10, S / 5] {
        mark_drag::send(&mut ed.state, &mut ed.engine, delta as i64);
        ed.sync();
        past_undo_merge();
    }
    assert_eq!(marker(&ed).position, 7 * S / 10);
    ed.undo();
    assert_eq!(marker(&ed).position, S / 2);
}

#[test]
fn a_jump_region_of_no_length_at_zero_can_be_dragged() {
    use opentone_core::handlers::mark_drag::{self, JumpPart, MarkDrag};
    let mut ed = editor();
    ed.send(EngineMessage::AddJump {
        bank_id: 0,
        cue_id: 0,
        start: 0,
        end: 0,
    });
    let jump = ed
        .engine
        .session()
        .get_bank(0)
        .unwrap()
        .get_cue(0)
        .unwrap()
        .jumps[0]
        .clone();
    for part in [JumpPart::Start, JumpPart::End, JumpPart::Body] {
        ed.state.interaction.mark_drag = Some(MarkDrag::Jump {
            from: jump.clone(),
            part,
            sent: None,
        });
        mark_drag::send(&mut ed.state, &mut ed.engine, (S / 2) as i64);
        ed.sync();
    }
}

#[test]
fn an_alt_drag_on_a_clip_sets_its_gain_in_one_undo_step() {
    let mut ed = editor();
    ed.state.interaction.gain_drag = Some(opentone_core::state::GainDragState {
        clip_id: 0,
        start_db: 0.0,
        db: 0.0,
        sent_db: None,
    });
    for (step, db) in [-3.0, -6.0, -9.0].into_iter().enumerate() {
        if step == 1 {
            past_undo_merge();
        }
        ed.state.interaction.gain_drag.as_mut().unwrap().db = db;
        opentone_core::handlers::clip_edit::send_gain_drag(&mut ed.state, &mut ed.engine);
        ed.sync();
    }
    let gain = |ed: &Editor| ed.element(0).clips[0].gain_db();
    assert!((gain(&ed) + 9.0).abs() < 1e-3, "{}", gain(&ed));
    ed.undo();
    assert!(gain(&ed).abs() < 1e-3, "back to 0 dB in one step");
}

// ---------- Banks, cues and names ----------

#[test]
fn showing_an_empty_bank_lets_go_of_the_cue_and_the_selection() {
    let mut ed = editor();
    ed.state.select_clip(0);
    ed.send(EngineMessage::CreateBank {
        name: "Empty Bank".into(),
        load_priority: opentone_runtime::LoadPriority::Essential,
    });
    opentone_core::handlers::banks::show_cue(&mut ed.state, &mut ed.engine, 1, None);
    ed.sync();
    assert_eq!(
        (ed.state.current_bank_id, ed.state.current_cue_id),
        (Some(1), None)
    );
    assert_eq!(ed.engine.active_cue(), None);
    assert!(ed.state.selection.selected_clip_id.is_none());
    // Delete with nothing selected leaves the other bank's clips alone.
    commands::delete_selection(&mut ed.state, &mut ed.engine);
    ed.sync();
    assert_eq!(ed.element(0).clips.len(), 2);
}

#[test]
fn undoing_the_deletion_of_a_bank_s_last_cue_shows_it_again() {
    let mut ed = editor();
    opentone_core::handlers::banks::delete_cue(&mut ed.engine, 0, 0);
    ed.sync();
    assert_eq!(
        (ed.state.current_bank_id, ed.state.current_cue_id),
        (Some(0), None)
    );
    ed.undo();
    assert_eq!(ed.engine.active_cue(), Some((0, 0)));
    assert_eq!(
        (ed.state.current_bank_id, ed.state.current_cue_id),
        (Some(0), Some(0)),
        "the cue the engine plays"
    );
}

/// Element and clip IDs start from 0 in every cue, so a selection or an open menu kept
/// across a change of the cue shown would act on another cue's things.
#[test]
fn the_cue_shown_changing_lets_go_of_the_selection_and_menus() {
    use opentone_core::state::{ContextMenuState, MenuTarget};
    let menu = || ContextMenuState {
        position: pos(0.0, 0.0),
        target: MenuTarget::Element { element_id: 0 },
    };
    let mut ed = editor();
    ed.send(EngineMessage::CreateCue {
        bank_id: 0,
        name: "Second".into(),
    });
    ed.state.interaction.context_menu = Some(menu());
    opentone_core::handlers::banks::show_cue(&mut ed.state, &mut ed.engine, 0, Some(1));
    ed.sync();
    assert!(ed.state.interaction.context_menu.is_none(), "showing a cue");

    // The cue shown goes, and the engine goes back to the first.
    ed.state.select_element(0);
    ed.state.interaction.context_menu = Some(menu());
    ed.undo();
    assert_eq!(ed.state.current_cue_id, Some(0));
    assert!(ed.state.selection.selected_element_id.is_none());
    assert!(ed.state.interaction.context_menu.is_none(), "undone away");
}

#[test]
fn new_banks_cues_and_state_groups_take_no_name_already_there() {
    use opentone_core::handlers::{banks, session};
    let mut ed = editor();
    let names =
        |ed: &Editor| -> Vec<String> { ed.state.banks.iter().map(|b| b.name.clone()).collect() };
    for _ in 0..2 {
        banks::create_bank(&ed.state, &mut ed.engine);
        ed.sync();
    }
    // The fixture's bank and "Bank 2", "Bank 3"; with "Bank 2" gone, the count says "Bank 3".
    banks::delete_bank(&mut ed.engine, 1);
    ed.sync();
    banks::create_bank(&ed.state, &mut ed.engine);
    ed.sync();
    let names = names(&ed);
    assert_eq!(
        names.iter().filter(|n| *n == "Bank 3").count(),
        1,
        "{names:?}"
    );
    assert!(names.contains(&"Bank 4".to_string()), "{names:?}");

    let bank = ed.state.banks[0].clone();
    banks::create_cue(&mut ed.engine, &bank);
    ed.sync();
    let cues: Vec<String> = ed.state.banks[0]
        .cue_infos
        .iter()
        .map(|c| c.name.clone())
        .collect();
    assert_eq!(cues.last().map(String::as_str), Some("Cue 2"));

    session::add_state_group(&mut ed.engine, &[]);
    ed.sync();
    let groups = ed.engine.session().state_groups.clone();
    session::add_state_group(&mut ed.engine, &groups);
    ed.sync();
    let groups: Vec<String> = ed
        .engine
        .session()
        .state_groups
        .iter()
        .map(|g| g.name.clone())
        .collect();
    assert_eq!(groups, ["Group 1", "Group 2"]);
}

#[test]
fn a_blank_rename_is_refused() {
    use opentone_core::handlers::banks;
    let mut ed = editor();
    assert_eq!(banks::rename_bank(&mut ed.engine, 0, "   "), None);
    assert_eq!(banks::rename_cue(&mut ed.engine, 0, 0, ""), None);
    assert_eq!(
        banks::rename_cue(&mut ed.engine, 0, 0, "  Intro ").as_deref(),
        Some("Intro")
    );
    ed.sync();
    assert_eq!(ed.state.banks[0].cue_infos[0].name, "Intro", "trimmed");
}

// ---------- Project files ----------

impl Editor {
    /// Load `path` (into the session, with `import_banks`, as a bank import) and wait for
    /// its audio, as the editor's frames do.
    fn load(&mut self, path: &std::path::Path, import_banks: bool) {
        opentone_core::handlers::project::start_project_load(
            &mut self.state,
            &self.engine,
            path.into(),
            import_banks,
        )
        .unwrap();
        self.wait_for_load();
    }

    /// Wait until a background project or bank load finishes and every clip it asked for is
    /// read (or failed to read), as the editor's frames do.
    fn wait_for_load(&mut self) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            self.sync();
            if self.state.pending_project.is_none() && self.engine.loads_in_progress() == 0 {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the load never finished"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        self.sync();
    }

    /// Put a clip of a real 480-sample file, `tone.wav` in `dir`, into element 1.
    fn add_file_clip(&mut self, dir: &std::path::Path) {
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
        let clip = self
            .engine
            .loader()
            .clip(&wav.to_string_lossy(), 0)
            .unwrap();
        self.send(EngineMessage::AddClip {
            bank_id: 0,
            cue_id: 0,
            element_id: 1,
            clip,
        });
    }

    fn is_modified(&self) -> bool {
        opentone_core::handlers::project::is_modified(&self.state, &self.engine)
    }
}

#[test]
fn save_writes_the_known_project_file_and_leaves_no_temporary_one() {
    let dir = temp_dir("save");
    let mut ed = editor();
    ed.add_file_clip(&dir);
    let path = dir.join("song.rgxproj");
    // As after a first "Save As" or a load: the session knows its file.
    ed.send(EngineMessage::SaveProject { path: path.clone() });
    opentone_core::handlers::project::save_project(
        &mut ed.state,
        &mut ed.engine,
        &NoDialogs,
        false,
    );
    ed.sync();
    let saved = std::fs::File::open(&path).expect("Save wrote the project file");
    let project = opentone_format::project::load::load_project_from_reader(saved).unwrap();
    assert_eq!(project.session.banks[0].cues[0].layers[0].elements.len(), 2);
    let message = ed.state.status_message.clone().unwrap();
    assert!(message.starts_with("Saved "), "{message}");
    assert!(!dir.join("song.rgxproj.saving").exists());
    assert!(!ed.is_modified());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn parameter_definitions_and_test_values_are_saved_and_load_back_unmodified() {
    let dir = temp_dir("parameters");
    let path = dir.join("song.rgxproj");
    let mut ed = editor();
    ed.send(EngineMessage::SaveProject { path: path.clone() });
    opentone_core::handlers::parameters::define(
        &mut ed.engine,
        "tension",
        Some(opentone_runtime::ParameterDef::new(0.0, 0.0, 1.0)),
        false,
    );
    ed.sync();
    assert!(ed.is_modified(), "a definition is an unsaved change");
    opentone_core::handlers::project::save_project(
        &mut ed.state,
        &mut ed.engine,
        &NoDialogs,
        false,
    );
    ed.sync();
    ed.engine.set_parameter("tension", 0.7);
    ed.sync();
    assert!(ed.is_modified(), "a test value is an unsaved change too");
    opentone_core::handlers::project::save_project(
        &mut ed.state,
        &mut ed.engine,
        &NoDialogs,
        false,
    );
    ed.sync();
    assert!(!ed.is_modified());
    let project = opentone_format::project::load::load_project_from_reader(
        std::fs::File::open(&path).unwrap(),
    )
    .unwrap();
    assert_eq!(
        project.ui_state.unwrap().parameter_values,
        [("tension".to_string(), 0.7)].into()
    );

    opentone_core::handlers::project::new_project(&mut ed.state, &mut ed.engine);
    ed.sync();
    ed.load(&path, false);
    let defined = ed.engine.session().parameters.get("tension").copied();
    assert_eq!(
        defined,
        Some(opentone_runtime::ParameterDef::new(0.0, 0.0, 1.0))
    );
    assert_eq!(ed.engine.parameter("tension"), 0.7);
    assert!(
        !ed.is_modified(),
        "a project just loaded has nothing unsaved"
    );

    // Removing the definition is undoable.
    opentone_core::handlers::parameters::define(&mut ed.engine, "tension", None, false);
    ed.sync();
    assert_eq!(ed.engine.session().parameters.get("tension"), None);
    ed.undo();
    assert_eq!(
        ed.engine.session().parameters.get("tension").copied(),
        defined
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn saving_clears_modified_after_shrinking_a_parameter_range_or_adding_label_only_param() {
    let dir = temp_dir("save_modified_params");
    let path = dir.join("proj.rgxproj");
    let mut ed = editor();
    // `tension` set to 0.8, then its range shrunk to 0..=0.5.
    let define = |ed: &mut Editor, max| {
        ed.engine.send(EngineMessage::DefineParameter {
            name: "tension".into(),
            definition: Some(opentone_runtime::ParameterDef::new(0.2, 0.0, max)),
        })
    };
    define(&mut ed, 1.0);
    ed.engine.set_parameter("tension", 0.8);
    define(&mut ed, 0.5);
    // And a parameter with labels only, set to one.
    ed.engine.send(EngineMessage::SetParameterLabels {
        name: "mood".into(),
        labels: vec![("calm".into(), 0.0)],
    });
    ed.engine.set_parameter("mood", 0.0);
    ed.sync();
    ed.send(EngineMessage::SaveProject { path: path.clone() });
    opentone_core::handlers::project::save_project(
        &mut ed.state,
        &mut ed.engine,
        &NoDialogs,
        false,
    );
    ed.sync();
    assert!(!ed.is_modified(), "project is clean after Save");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_bank_file_is_imported_as_a_new_bank_with_its_parameter_definitions() {
    let dir = temp_dir("bank");
    let mut ed = editor();
    ed.add_file_clip(&dir);
    // A rule reading a defined parameter: the bank file carries the definition.
    ed.send(EngineMessage::SetElementBehaviorParams {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
        params: Some(serde_json::json!({"default_clip": 0, "rules": [{"target_clip": 0,
            "predicate": {"kind": "ExternalParamCmp", "key": "tension", "op": "Gt", "value": 0.5}}]})),
    });
    let definition = opentone_runtime::ParameterDef::new(0.5, 0.0, 2.0);
    opentone_core::handlers::parameters::define(&mut ed.engine, "tension", Some(definition), false);
    ed.sync();
    let path = dir.join("Default Bank.rgxbank");
    let bank_file = opentone_core::project_util::build_bank_project(&ed.state, 0).unwrap();
    opentone_core::handlers::project::write_project(&path, &bank_file).unwrap();
    opentone_core::handlers::parameters::define(&mut ed.engine, "tension", None, false);
    ed.sync();

    ed.load(&path, true);
    let session = ed.engine.session();
    assert_eq!(
        session.parameters.get("tension"),
        Some(&definition),
        "it comes with the bank"
    );
    assert_eq!(
        session.banks.len(),
        2,
        "the session keeps its bank and gains one"
    );
    let imported = session.get_bank(1).unwrap();
    // Its name is the session's own bank's, so it is numbered: games find banks by name.
    assert_eq!(imported.name, "Default Bank 2");
    assert!(imported.is_loaded);
    assert_eq!(
        imported.cues.values().next().unwrap().layers[0]
            .elements
            .len(),
        2
    );
    assert_eq!(imported.memory_usage(), 480 * 4, "its audio was loaded");
    // The fixture's clips are made in memory under paths that do not exist: imported, they
    // are missing, and say so.
    let missing = ed.state.session.as_ref().unwrap().missing_files.clone();
    assert_eq!(missing, ["/audio/kick.wav", "/audio/snare.wav"]);
    assert!(ed.engine.can_undo(), "an import can be undone");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- Dragging the loop's ends ----------

#[test]
fn a_loop_end_drag_is_one_undo_step() {
    use commands::LoopEnd;
    let mut ed = editor();
    commands::set_loop_range(&mut ed.state, &mut ed.engine, S, 2 * S);
    ed.sync();
    // An edit to something else, so the drag starts an undo step of its own: edits of the
    // loop's range less than a second apart join, as a drag of a field's do.
    ed.send(move_element(1, 3 * S, S));
    commands::begin_loop_drag(&mut ed.state, LoopEnd::End);
    for tenths in 1..=5 {
        commands::drag_loop(&mut ed.state, &mut ed.engine, tenths * S as i64 / 10);
        ed.sync();
        if tenths == 2 {
            past_undo_merge();
        }
    }
    assert_eq!(ed.engine_loop(), (true, S, 25 * S / 10));
    ed.undo();
    assert_eq!(ed.engine_loop(), (true, S, 2 * S), "one undo step");
}

#[test]
fn a_dragged_loop_end_stops_at_the_shortest_loop_and_leaves_the_other_end() {
    use commands::LoopEnd;
    let mut ed = editor();
    commands::set_loop_range(&mut ed.state, &mut ed.engine, S, 2 * S);
    ed.sync();
    let ten_ms = S / 100;
    commands::begin_loop_drag(&mut ed.state, LoopEnd::Start);
    commands::drag_loop(&mut ed.state, &mut ed.engine, 5 * S as i64);
    ed.sync();
    assert_eq!(ed.engine_loop(), (true, 2 * S - ten_ms, 2 * S));
    ed.state.interaction.loop_drag = None;
    commands::begin_loop_drag(&mut ed.state, LoopEnd::End);
    commands::drag_loop(&mut ed.state, &mut ed.engine, -5 * S as i64);
    ed.sync();
    assert_eq!(ed.engine_loop(), (true, 2 * S - ten_ms, 2 * S));
}

#[test]
fn alt_click_moves_the_nearer_loop_end_snapped() {
    let mut ed = editor();
    ed.state.snap_enabled = true;
    ed.state.snap_interval_samples = S / 2;
    commands::set_loop_range(&mut ed.state, &mut ed.engine, S, 3 * S);
    ed.sync();
    commands::move_nearer_loop_end(&mut ed.state, &mut ed.engine, 7 * S / 10);
    ed.sync();
    assert_eq!(
        ed.engine_loop(),
        (true, S / 2, 3 * S),
        "the start, to the grid"
    );
    commands::move_nearer_loop_end(&mut ed.state, &mut ed.engine, 33 * S / 10);
    ed.sync();
    assert_eq!(ed.engine_loop(), (true, S / 2, 7 * S / 2), "the end");
}

#[test]
fn a_loop_drawn_backwards_on_the_ruler_is_one_undo_step_with_its_switch() {
    let mut ed = editor();
    let before = ed.engine_loop();
    commands::begin_loop_draw(&mut ed.state, 3 * S);
    // Each step a frame of its own, backwards to 1.5 s.
    for quarters in 1..=6 {
        commands::draw_loop(&mut ed.state, &mut ed.engine, 3 * S - quarters * S / 4);
        ed.sync();
        if quarters == 3 {
            past_undo_merge();
        }
    }
    assert_eq!(ed.engine_loop(), (true, 3 * S / 2, 3 * S));
    assert_eq!(ed.state.playhead_position, 0, "the playhead stays");
    ed.undo();
    assert_eq!(
        ed.engine_loop(),
        before,
        "one undo step, the switch with it"
    );
}

#[test]
fn a_project_reopens_on_the_cue_it_was_saved_on_even_where_names_repeat() {
    use opentone_core::handlers::banks;
    let dir = temp_dir("reopen_cue");
    let path = dir.join("song.rgxproj");
    let mut ed = editor();
    // Two banks, each with a cue named "Intro"; the second bank's on show.
    banks::rename_cue(&mut ed.engine, 0, 0, "Intro");
    banks::create_bank(&ed.state, &mut ed.engine);
    ed.sync();
    let second = ed.state.banks[1].clone();
    banks::create_cue(&mut ed.engine, &second);
    ed.sync();
    banks::rename_cue(&mut ed.engine, second.id, 0, "Intro");
    banks::show_cue(&mut ed.state, &mut ed.engine, second.id, Some(0));
    ed.sync();
    ed.send(EngineMessage::SaveProject { path: path.clone() });
    opentone_core::handlers::project::save_project(
        &mut ed.state,
        &mut ed.engine,
        &NoDialogs,
        false,
    );
    ed.sync();

    opentone_core::handlers::project::new_project(&mut ed.state, &mut ed.engine);
    ed.sync();
    ed.load(&path, false);
    assert_eq!(
        (ed.state.current_bank_id, ed.state.current_cue_id),
        (Some(second.id), Some(0)),
        "the second bank's Intro, not the first's"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn undo_in_the_middle_of_a_drag_ends_the_drag() {
    let mut ed = editor();
    // An edit of something else first: a step of its own.
    opentone_core::handlers::cue_edits::CueEdits::new(&mut ed.engine, 0, 0)
        .rename_element(1, "Renamed".into());
    ed.sync();
    // An Alt+drag on the kick's gain, two steps in, then Ctrl+Z.
    ed.state.interaction.gain_drag = Some(opentone_core::state::GainDragState {
        clip_id: 0,
        start_db: 0.0,
        db: 0.0,
        sent_db: None,
    });
    for db in [-3.0, -6.0] {
        ed.state.interaction.gain_drag.as_mut().unwrap().db = db;
        opentone_core::handlers::clip_edit::send_gain_drag(&mut ed.state, &mut ed.engine);
        ed.sync();
    }
    commands::step_history(&mut ed.state, &mut ed.engine, true);
    ed.sync();
    assert!(ed.state.interaction.gain_drag.is_none(), "the drag is over");
    // Were it still on, its next step would join the rename's undo step.
    if let Some(drag) = ed.state.interaction.gain_drag.as_mut() {
        drag.db = -9.0;
        opentone_core::handlers::clip_edit::send_gain_drag(&mut ed.state, &mut ed.engine);
        ed.sync();
        ed.undo();
    }
    assert_eq!(ed.element(1).name, "Renamed", "the rename stays");
}

#[test]
fn deleting_the_cue_on_show_stays_in_its_bank() {
    use opentone_core::handlers::banks;
    let mut ed = editor();
    let bank = ed.state.banks[0].clone();
    banks::create_cue(&mut ed.engine, &bank);
    ed.sync();
    // The fixture's cue 0 on show, and deleted.
    banks::delete_cue(&mut ed.engine, 0, 0);
    ed.sync();
    assert_eq!(ed.state.current_bank_id, Some(0), "still in its bank");
    assert_eq!(ed.state.current_cue_id, Some(1), "on the cue left in it");
    assert_eq!(
        ed.engine.active_cue(),
        Some((0, 1)),
        "which the engine plays and edits"
    );
    // The last cue of the bank deleted: the bank stays on show, empty.
    banks::delete_cue(&mut ed.engine, 0, 1);
    ed.sync();
    assert_eq!(
        (ed.state.current_bank_id, ed.state.current_cue_id),
        (Some(0), None)
    );
}

#[test]
fn a_field_dragged_with_pauses_is_one_undo_step() {
    use opentone_core::handlers::cue_edits::CueEdits;
    let mut ed = editor();
    // An edit of something else first, so the drag starts a step of its own.
    CueEdits::new(&mut ed.engine, 0, 0).rename_element(0, "Renamed".into());
    ed.sync();
    // Element 1's Start field dragged from 1 s to 1.3 s, pausing past the engine's
    // one-second join halfway: the frames after the first are during the drag.
    let element = ed.element(1);
    for (step, start) in [1.1, 1.2, 1.3].into_iter().enumerate() {
        if step == 2 {
            past_undo_merge();
        }
        let info = opentone_runtime::ElementInfo::from(&element);
        CueEdits::new(&mut ed.engine, 0, 0)
            .during_drag(step > 0)
            .set_element_timing(&info, start, 1.0, SR);
        ed.sync();
    }
    assert_eq!(ed.element(1).start_time_samples, 13 * S / 10);
    ed.undo();
    assert_eq!(
        ed.element(1).start_time_samples,
        S,
        "the whole drag undone at once"
    );
    assert_eq!(ed.element(0).name, "Renamed", "and nothing before it");
}

// ---------- Host file dialogs ----------

/// File dialogs that record each request and answer with a fixed path (or cancel).
#[derive(Default)]
struct MockDialogs {
    pick_file: Option<std::path::PathBuf>,
    pick_files: Option<Vec<std::path::PathBuf>>,
    save_file: Option<std::path::PathBuf>,
    requests: std::cell::RefCell<Vec<opentone_core::dialogs::FileRequest>>,
}

impl opentone_core::dialogs::FileDialogs for MockDialogs {
    fn pick_file(
        &self,
        request: &opentone_core::dialogs::FileRequest,
    ) -> Option<std::path::PathBuf> {
        self.requests.borrow_mut().push(request.clone());
        self.pick_file.clone()
    }

    fn pick_files(
        &self,
        request: &opentone_core::dialogs::FileRequest,
    ) -> Option<Vec<std::path::PathBuf>> {
        self.requests.borrow_mut().push(request.clone());
        self.pick_files.clone()
    }

    fn save_file(
        &self,
        request: &opentone_core::dialogs::FileRequest,
    ) -> Option<std::path::PathBuf> {
        self.requests.borrow_mut().push(request.clone());
        self.save_file.clone()
    }
}

/// What the editor holds of the session is current straight after the project is
/// replaced or saved, not a frame later: a host may snapshot or export at once, and a save
/// must write what it marks as saved.
#[test]
fn the_session_is_current_straight_after_loading_starting_afresh_or_saving() {
    use opentone_core::handlers::project;
    let dir = temp_dir("current_session");
    let path = dir.join("song.rgxproj");
    let mut ed = editor();
    let model = project::snapshot_project(&ed.state, None).unwrap();

    project::new_project(&mut ed.state, &mut ed.engine);
    let empty = project::snapshot_project(&ed.state, None).unwrap();
    assert!(
        empty.session.banks[0].cues[0].layers.is_empty(),
        "the new session"
    );

    project::load_project_from_model(&mut ed.state, &mut ed.engine, model, None, None);
    let loaded = project::snapshot_project(&ed.state, None).unwrap();
    assert_eq!(loaded.session.banks[0].cues[0].layers[0].elements.len(), 2);
    ed.sync();

    // A rename sent this frame, before the editor has heard of it.
    ed.engine.send(EngineMessage::RenameElementInCue {
        bank_id: 0,
        cue_id: 0,
        element_id: 0,
        new_name: "Renamed".into(),
    });
    let dialogs = MockDialogs {
        save_file: Some(path.clone()),
        ..Default::default()
    };
    project::save_project(&mut ed.state, &mut ed.engine, &dialogs, false);
    ed.sync();
    assert!(!ed.is_modified());
    let saved = opentone_format::project::load::load_project_from_reader(
        std::fs::File::open(&path).unwrap(),
    )
    .unwrap();
    let element = &saved.session.banks[0].cues[0].layers[0].elements[0];
    assert_eq!(element.name, "Renamed", "what is marked saved");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn save_as_and_load_project_ask_the_host_dialogs() {
    use opentone_core::handlers::project;
    let dir = temp_dir("dialogs_project");
    let first = dir.join("first.rgxproj");
    let second = dir.join("second.rgxproj");
    let mut ed = editor();

    // First save has no known path: suggests "untitled.rgxproj".
    let save_first = MockDialogs {
        save_file: Some(first.clone()),
        ..Default::default()
    };
    project::save_project(&mut ed.state, &mut ed.engine, &save_first, false);
    ed.sync();
    assert!(first.is_file());
    let req = &save_first.requests.borrow()[0];
    assert_eq!(req.extensions, &["rgxproj"]);
    assert_eq!(req.directory, None);
    assert_eq!(req.file_name.as_deref(), Some("untitled.rgxproj"));

    // Save As suggests the current file's folder and name.
    let save_second = MockDialogs {
        save_file: Some(second.clone()),
        ..Default::default()
    };
    project::save_project(&mut ed.state, &mut ed.engine, &save_second, true);
    ed.sync();
    assert!(second.is_file());
    let req = &save_second.requests.borrow()[0];
    assert_eq!(req.directory.as_deref(), Some(dir.as_path()));
    assert_eq!(req.file_name.as_deref(), Some("first.rgxproj"));

    // Cancelling Save As leaves the known path alone.
    project::save_project(&mut ed.state, &mut ed.engine, &NoDialogs, true);
    ed.sync();
    assert_eq!(project::project_name(&ed.state), "second.rgxproj");

    // Pick and load reads the chosen project back.
    project::new_project(&mut ed.state, &mut ed.engine);
    ed.sync();
    assert_eq!(project::project_name(&ed.state), "Untitled");
    let load = MockDialogs {
        pick_file: Some(second.clone()),
        ..Default::default()
    };
    project::pick_and_load_project(&mut ed.state, &mut ed.engine, &load);
    ed.wait_for_load();
    assert_eq!(load.requests.borrow()[0].extensions, &["rgxproj"]);
    assert_eq!(project::project_name(&ed.state), "second.rgxproj");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bank_and_runtime_exports_ask_the_host_dialogs() {
    use opentone_core::handlers::project;
    let dir = temp_dir("dialogs_export");
    let bank_path = dir.join("Default Bank.rgxbank");
    let export_path = dir.join("game.otex");
    let mut ed = editor();

    let export_bank = MockDialogs {
        save_file: Some(bank_path.clone()),
        ..Default::default()
    };
    project::export_bank(&mut ed.state, 0, &export_bank);
    assert!(bank_path.is_file());
    let req = &export_bank.requests.borrow()[0];
    assert_eq!(req.extensions, &["rgxbank"]);
    assert_eq!(req.file_name.as_deref(), Some("Default Bank.rgxbank"));

    let import_bank = MockDialogs {
        pick_file: Some(bank_path.clone()),
        ..Default::default()
    };
    project::import_bank(&mut ed.state, &ed.engine, &import_bank);
    ed.wait_for_load();
    assert_eq!(
        import_bank.requests.borrow()[0].extensions,
        &["rgxbank", "rgxproj"]
    );
    assert_eq!(ed.state.banks.len(), 2, "imported bank added alongside");

    let export_runtime = MockDialogs {
        save_file: Some(export_path.clone()),
        ..Default::default()
    };
    let msg = project::attempt_export(&ed.state, &export_runtime).unwrap();
    assert!(msg.is_some());
    assert!(export_path.is_file());
    let req = &export_runtime.requests.borrow()[0];
    assert_eq!(req.extensions, &["otex"]);
    assert_eq!(req.file_name.as_deref(), Some("session.otex"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn asset_import_and_locate_missing_ask_the_host_dialogs() {
    let dir = temp_dir("dialogs_assets");
    let a = dir.join("a.wav");
    let b = dir.join("b.wav");
    let found = dir.join("kick.wav");
    write_wav(&a, 0.1);
    write_wav(&b, 0.1);
    write_wav(&found, 0.1);
    let mut ed = editor();

    // Asset import asks for multiple WAV files and lists them.
    let pick_assets = MockDialogs {
        pick_files: Some(vec![a.clone(), b.clone()]),
        ..Default::default()
    };
    opentone_core::handlers::assets::pick_and_import(&mut ed.state, &pick_assets);
    assert_eq!(
        pick_assets.requests.borrow()[0].extensions,
        &["wav", "WAV", "ogg", "OGG"]
    );
    assert_eq!(ed.state.imported_assets.len(), 2);

    // Locate missing asks for the missing file by name and relinks the clip to it.
    let locate = MockDialogs {
        pick_file: Some(found.clone()),
        ..Default::default()
    };
    commands::locate_missing(&mut ed.state, &mut ed.engine, &locate, "/audio/kick.wav");
    ed.sync();
    let req = &locate.requests.borrow()[0];
    assert_eq!(req.extensions, &["wav", "WAV", "ogg", "OGG"]);
    assert_eq!(req.file_name.as_deref(), Some("kick.wav"));
    assert!(
        req.title
            .as_deref()
            .is_some_and(|t| t.contains("/audio/kick.wav"))
    );
    assert_eq!(ed.element(0).clips[0].asset_id, found.to_string_lossy());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn undoing_a_relink_lists_the_old_file_again_in_its_place() {
    let dir = temp_dir("relink_undo");
    let found = dir.join("kick.wav");
    write_wav(&found, 0.1);
    let found = found.to_string_lossy().into_owned();
    let mut ed = editor();
    let listed = ["/audio/kick.wav", "/audio/snare.wav"].map(String::from);
    ed.state.imported_assets = listed.to_vec();
    opentone_core::handlers::project::mark_saved(&mut ed.state, &mut ed.engine);
    ed.sync();
    assert!(!ed.is_modified());

    commands::relink(
        &mut ed.state,
        &mut ed.engine,
        "/audio/kick.wav",
        std::path::Path::new(&found),
    );
    ed.sync();
    assert_eq!(ed.state.imported_assets, [found.clone(), listed[1].clone()]);
    commands::step_history(&mut ed.state, &mut ed.engine, true);
    ed.sync();
    assert_eq!(ed.element(0).clips[0].asset_id, "/audio/kick.wav");
    assert_eq!(ed.state.imported_assets, listed);
    assert!(!ed.is_modified(), "back as saved");
    commands::step_history(&mut ed.state, &mut ed.engine, false);
    ed.sync();
    assert_eq!(ed.state.imported_assets, [found, listed[1].clone()]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn in_memory_project_round_trips_with_relative_asset_root_and_mark_saved() {
    use opentone_core::handlers::project;
    let dir = temp_dir("in_memory_project");
    let root = dir.join("assets");
    let sub = root.join("sfx");
    std::fs::create_dir_all(&sub).unwrap();
    let wav = sub.join("ping.wav");
    write_wav(&wav, 0.1);

    let mut ed = editor();
    opentone_core::handlers::assets::import_paths(&mut ed.state, [wav.clone()]);
    let clip = ed.engine.loader().clip(&wav.to_string_lossy(), 0).unwrap();
    ed.send(EngineMessage::AddClip {
        bank_id: 0,
        cue_id: 0,
        element_id: 1,
        clip,
    });
    ed.sync();
    assert!(ed.is_modified());

    // Snapshot with asset_root rewrites paths inside root to portable relative paths.
    let snapshot = project::snapshot_project(&ed.state, Some(&root)).unwrap();
    assert_eq!(snapshot.assets.len(), 1);
    assert_eq!(snapshot.assets[0].path, "sfx/ping.wav");
    assert_eq!(
        snapshot.session.banks[0].cues[0].layers[0].elements[1].clips[0].asset_path,
        "sfx/ping.wav"
    );

    // Host marks saved without a .rgxproj path: dirty state clears.
    project::mark_saved(&mut ed.state, &mut ed.engine);
    assert!(!ed.is_modified());

    // Reset and load synchronously from the in-memory Project, resolving relative paths.
    project::new_project(&mut ed.state, &mut ed.engine);
    ed.sync();
    let warnings = project::load_project_from_model(
        &mut ed.state,
        &mut ed.engine,
        snapshot.clone(),
        Some(&root),
        None,
    );
    ed.sync();
    assert!(
        warnings.iter().all(|w| !w.contains("ping.wav")),
        "resolved ping.wav should load cleanly: {warnings:#?}"
    );
    assert!(!ed.is_modified());
    assert_eq!(
        ed.state.imported_assets,
        vec![wav.to_string_lossy().into_owned()]
    );
    assert_eq!(ed.element(1).clips[0].asset_id, wav.to_string_lossy());

    // Background in-memory load also completes via wait_for_load. It has no file, so it
    // is no recent project.
    project::new_project(&mut ed.state, &mut ed.engine);
    ed.sync();
    ed.state.recent = Some(opentone_core::recent::RecentProjects::load(
        dir.join("recent.json"),
    ));
    project::start_project_load_from_model(
        &mut ed.state,
        &ed.engine,
        snapshot,
        Some(&root),
        "host-project",
    )
    .unwrap();
    ed.wait_for_load();
    assert_eq!(ed.element(1).clips[0].asset_id, wav.to_string_lossy());
    assert_eq!(
        ed.state.recent.as_ref().unwrap().projects(),
        &[] as &[std::path::PathBuf]
    );

    // Direct runtime export writes .otex + diagnostics without a file dialog.
    let export_path = dir.join("build.otex");
    let msg = project::export_runtime_to_path(&ed.state, &export_path)
        .unwrap()
        .expect("session present");
    assert!(msg.contains("Exported"));
    assert!(export_path.is_file());
    assert!(export_path.with_extension("diagnostics.json").is_file());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_marker_added_after_another_edit_in_the_same_frame_is_the_one_selected() {
    let mut ed = editor();
    ed.send(EngineMessage::AddMarker {
        bank_id: 0,
        cue_id: 0,
        name: "Old".into(),
        position: S,
    });
    // Another edit, then the new marker, before the editor next hears from the engine.
    ed.engine.send(EngineMessage::AddLayerToCue {
        bank_id: 0,
        cue_id: 0,
    });
    commands::add_marker(&mut ed.state, &mut ed.engine, 2 * S);
    ed.sync();
    let cue = ed.state.current_cue().unwrap();
    let new = cue.markers.iter().find(|m| m.position == 2 * S).unwrap().id;
    assert_eq!(ed.state.selection.selected_marker_id, Some(new));
}

#[test]
fn a_new_project_opens_at_its_start() {
    let mut ed = editor();
    ed.state.viewport.view_offset_samples = 90 * S as i64;
    opentone_core::handlers::project::new_project(&mut ed.state, &mut ed.engine);
    assert_eq!(ed.state.viewport.view_offset_samples, 0);
}

#[test]
fn a_new_marker_does_not_take_the_name_of_one_there() {
    let mut ed = editor();
    for (name, position) in [("Marker 1", S), ("Marker 2", 2 * S)] {
        ed.send(EngineMessage::AddMarker {
            bank_id: 0,
            cue_id: 0,
            name: name.into(),
            position,
        });
    }
    let first = ed.state.current_cue().unwrap().markers[0].id;
    ed.send(EngineMessage::DeleteMarker {
        bank_id: 0,
        cue_id: 0,
        marker_id: first,
    });
    commands::add_marker(&mut ed.state, &mut ed.engine, 3 * S);
    ed.sync();
    let mut names: Vec<_> = ed
        .state
        .current_cue()
        .unwrap()
        .markers
        .iter()
        .map(|m| m.name.clone())
        .collect();
    names.sort();
    assert_eq!(names, ["Marker 2", "Marker 3"]);
}
