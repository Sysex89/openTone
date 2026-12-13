# Open issues

Known problems and missing pieces, roughly by priority within each group. Remove an entry
when it is fixed; add new ones as they are found.

## Bugs

### High

- **Infinite per-frame SetClipTrim spam & dirtying of saved projects in clip_trim_fields**
  - daw_ui/src/ui/inspector.rs:1127-1171 (related: daw_ui/src/ui/inspector.rs:2171-2199)
  - When a clip is left-trimmed to the end of its file (source_offset + length ==
    source_length) and IEEE-754 rounding yields file - start < length by 1 ULP (e.g. 10_000
    + 48_000 = 58_000 at 48 kHz), DragValue (which defaults to clamp_existing_to_range:
    true) silently clamps length and marks itself changed every frame. set_trim_seconds
    rounds back to 48_000, repeating forever—immediately re-dirtying saved projects, wiping
    redo, and republishing the audio graph every frame.
  - Similarly, timing_fields clamps elements shorter than MIN_ELEMENT_SECONDS (10 ms)
    immediately on selection without user input.
- **Volume curve line and hovered/dragged handles are invisible in daw_app**
  - daw_ui/src/ui/curve_editor.rs:111, daw_ui/src/ui/curve_editor.rs:161,
    daw_ui/src/ui/curve_editor.rs:202, daw_app/src/app.rs:68, daw_app/src/app.rs:96-100
  - apply_windows95_style sets both visuals.extreme_bg_color and
    visuals.selection.stroke.color to rgb(240, 240, 240). curve_editor fills the plot
    background with extreme_bg_color and strokes the curve and active handles with
    selection.stroke.color (zero contrast).
- **daw_app opens a new X11 connection and blocks on a synchronous round-trip every frame on
  Linux (regression from 7411de7)**
  - daw_app/src/app.rs:45-58, daw_app/src/platform.rs:25-51
  - DawApp::ui calls platform::pointer_in_window unconditionally every frame (with
    request_repaint() every frame), performing x11rb::connect(None) +
    query_pointer().reply() 60–144+ times/sec even though hints.pointer_in_window is only
    read when files are dropped.
- **Timeline snap grid is 100% occluded by opaque track fills and has no spacing cap**
  - daw_ui/src/ui/timeline.rs:106-145, daw_ui/src/ui/timeline.rs:341-398,
    daw_ui/src/ui/timeline.rs:422-423
  - draw_snap_grid (and dnd_hover_overlay) paint before draw_tracks_and_clips /
    draw_no_cue_message, which fill the exact same area with opaque track/empty backgrounds.
  - draw_snap_grid has no minimum pixel-spacing guard (unlike draw_beats): at low zoom with
    a small snap interval (e.g. 1–5 ms), it emits 24,000–120,000 hidden line segments per
    frame.
- **Timeline drawing is unclipped, painting over Track Headers when scrolled horizontally**
  - daw_ui/src/ui/timeline.rs:60-76, daw_ui/src/ui/timeline.rs:1167-1241
  - scope_builder inherits the parent clip rect covering TrackHeaders. When
    view_offset_samples > 0, draw_playhead, unclamped loop handles in draw_loop_region,
    elements, and clips paint directly across the Track Headers column.
- **Permanent NaN audio output lockup on +Infinity master or layer volume**
  - runtime/src/handle/edit.rs:56-58, runtime/src/handle/edit.rs:414-419,
    runtime/src/export.rs:94, runtime/src/engine.rs:1391-1403, runtime/src/graph.rs:843-857
  - Volume setters only guard !is_nan() instead of is_finite(). Setting +Infinity drives the
    smoothed gain to INFINITY, and restoring any finite volume computes INFINITY +
    (-INFINITY) = NaN. Because (NaN - target).abs() < 1e-5 is always false, the engine
    outputs NaN permanently.
- **CueGraph::restore sets has_played = true prematurely, breaking Random pass counts,
  avoid_last/shuffle on seek, and non-Random elements**
  - runtime/src/graph.rs:512-523, runtime/src/graph.rs:1254-1284,
    runtime/src/graph.rs:1334-1340
  - After Stop/restart of a cue with a remembering Random element: (a) show() reports pass:
    1 before entry and pass: 2 on the first pass; (b) seeking inside the element before its
    first pass hits resumes = true and replays the previous clip despite avoid_last/shuffle;
    (c) restore omits the kind == ElementType::Random check, corrupting
    Sequential/RoundRobin elements whose type was changed from Random.
- **Pickup transitions depend on voice slot index order, losing or prematurely emitting
  handover events**
  - runtime/src/engine.rs:1171-1177, runtime/src/engine.rs:1248-1252,
    runtime/src/engine.rs:1305-1358
  - render_voices iterates slots 0..MAX_VOICES in ascending order for the whole block. On
    the handover block, if entering < slot (every second pickup transition), entering
    renders at..frames while still Role::Entering (id == None), silently dropping entry
    Beat/Marker/CueEnded/ElementActivity events; if entering > slot, entering renders its
    pre-handover pickup stretch 0..at after promotion, emitting those events prematurely.
- **Non-main bridge transition race resurrects a finished voice as a zombie voice**
  - runtime/src/handle.rs:1624-1641, runtime/src/handle.rs:1671-1690
  - If a non-looping bridge finishes before poll_events drains CueChanged + VoiceEnded,
    CueChanged queues Command::Transition(voice -> B), VoiceEnded removes voice from
    self.voices/self.beds and emits UIEvent::VoiceEnded, and self.flush() still sends
    Command::Transition—which engine::transition starts as a fresh voice unknown to the
    handle/state group.
- **Outbox head-of-line deadlock when in_flight == MAX_IN_FLIGHT**
  - runtime/src/handle.rs:33, runtime/src/handle.rs:2696-2725
  - MAX_IN_FLIGHT is 48, but MAX_VOICES = 16 voices + 16 pending transitions + preview +
    stinger can reach 51. If in_flight hits 48 while paused and a comes_back > 0 command
    sits at the front of outbox, flush() breaks before sending subsequent
    Play/Stop/StopVoice commands, permanently deadlocking engine control.
- **Format 1.10 exit/entry settings silently lost on file_format load → save round-trip (or
  partial leave/enter edit)**
  - file_format/src/project/model.rs:148-198, file_format/src/project/load.rs:16-60
  - exit and entry have skip_serializing, leave and enter have skip_serializing_if =
    is_default, and load_project_from_reader never migrates exit → leave or entry → enter.
    Loading and re-saving a 1.10 project drops both fields; mutating any other field of
    cue.leave (e.g. tail_ms) also causes effective_leave() to discard cue.exit.
- **bundle_assets silently truncates audio files to 0 bytes if source and destination are
  the same file**
  - file_format/src/export/bundle.rs:40-55
  - std::fs::copy(source, dir.join(&file_name)) has no same-file check; on Unix, copying a
    file onto itself (e.g., re-bundling in place or via symlink/hardlink) truncates it to 0
    bytes and returns Ok(0).
- **DawState::update_session desyncs from active_cue after undoing deletion of a bank's last
  cue**
  - daw_core/src/state.rs:425-442
  - (Some(_), None) => true treats (bank, None) as valid even after Undo restores the cue
    and sets active_cue = Some((0, 0)), leaving the UI showing No cue selected while
    playback runs Cue 0.
- **Cue switches and session updates leave dangling selections / uncancelled context menus
  that collide across cues**
  - daw_core/src/handlers/banks.rs:39-53, daw_core/src/state.rs:425-442
  - banks::show_cue never calls state.cancel_interactions(), and update_session never clears
    selection/interactions when falling back to active_cue or pruning deleted IDs. Because
    element/layer/clip/mark IDs start at 0 in every cue, an open context menu or stale
    selection from Cue A mutates/deletes ID 0 in Cue B.
- **Inclusive <= in find_element_at_position steals clips into adjacent neighbor elements**
  - daw_core/src/utils/coordinates.rs:126, daw_core/src/handlers/drag_drop.rs:561-574
  - With adjacent elements A [0, 48000] and B [48000, 96000], dragging a clip in B to B's
    left edge (t = 48000) matches A (48000 <= 48000) and ejects the clip into A at offset
    48000.
- **Stale state.session after synchronous load_project_from_model / new_project, async
  finish_project_load, and same-frame save_project**
  - daw_core/src/handlers/project.rs:69-89, daw_core/src/handlers/project.rs:224-260,
    daw_core/src/handlers/project.rs:430-453, daw_core/src/handlers/engine_events.rs:10-66
  - switch_to_loaded and new_project update imported_assets and queue SessionUpdated without
    syncing state.session/state.banks. Calling snapshot_project or export_runtime_to_path
    right after load_project_from_model returns None or a hybrid of old session + new
    assets. In handle_engine_events, finish_project_load runs after poll_events(), causing a
    1-frame stale project state. save_project_logic serializes state.session while marking
    engine's (potentially newer) version clean.

### Medium

- **start_project_load_from_model pollutes RecentProjects (recent.json) with a UI display
  label**
  - daw_core/src/handlers/project.rs:118-122, daw_core/src/handlers/project.rs:389-392
  - Passes PathBuf::from(label) as PendingProjectLoad::path, which finish_project_load
    passes to remember_project and saves into recent.json as <cwd>/<label>.
- **Undoing commands::relink loses the original asset from imported_assets and leaves
  is_modified stuck true**
  - daw_core/src/handlers/commands.rs:721-735
  - relink overwrites from with to in imported_assets without recording from in
    removed_assets, so relist_used_assets on Undo cannot restore from or remove to.
- **No-op drags/resizes pollute undo & dirty state; multi-element drag splits into N undo
  steps; missing targets fall back to ID/track 0**
  - daw_core/src/handlers/drag_drop.rs:379-493, daw_core/src/handlers/drag_drop.rs:658-693
  - complete_element_drag, complete_element_resize, and apply_clip_drop send edit messages
    even when nothing moved, fail to join multi- element moves with continue_undo_step(),
    and silently fall back to 0 if the dragged/resized element disappeared.
- **advance_pending_drops collides on queued drops, leaks on deleted layers, and survives
  Undo**
  - daw_core/src/handlers/engine_events.rs:69-115, daw_core/src/handlers/commands.rs:8-18
  - Multiple PendingDrops in one batch match the same new layer/element; AwaitElement loops
    forever if *layer_id is deleted; step_history doesn't clear pending_drops, letting a
    cancelled drop hijack a later unrelated track/element creation.
- **live_client::game_on_cue ignores LiveClient::is_connected(), keeping frozen game state
  after disconnect**
  - daw_core/src/live_client.rs:120-139
  - When game_panel isn't drawn (e.g., embedded timeline-only host), game_on_cue continues
    returning the disconnected game's last playhead/selection indefinitely.
- **assets::wav_files_in follows directory symlinks without cycle detection (infinite loop /
  OOM)**
  - daw_core/src/handlers/assets.rs:93-114
  - Uses path.is_dir() (follows symlinks) with no visited set.
- **delete_selection and delete_track don't cancel active drags on deleted items**
  - daw_core/src/handlers/commands.rs:253-306, daw_core/src/handlers/commands.rs:359-369
  - Leaves mark_drag, clip_edit, gain_drag, and (for delete_track) element/clip drags active
    after deletion.
- **Loop handle interaction misses x-bounds/occlusion checks and conflicts with ruler
  playhead scrubbing**
  - daw_ui/src/ui/timeline.rs:226-238, daw_ui/src/ui/timeline.rs:1286-1315
  - in_timeline and on_ruler only check pos.y (allowing clicks in sidebars/modals to drag
    loop handles or Alt+click loop ends), and ruler_input doesn't check loop_drag.is_none()
    or !alt, scrubbing the playhead simultaneously while dragging a loop handle.
- **Single-frame click/right-click on clips fails to select the clip; Delete Clip deletes
  the wrong selection**
  - daw_ui/src/ui/timeline.rs:713-720, daw_ui/src/ui/context_menu.rs:328-334
  - clip_input only selects on is_pointer_button_down_on() (false on same-frame
    press+release taps), so Delete Clip invokes delete_selection on whatever else was
    previously selected.
- **Embedded AudioEditor regressions: theme reset to None never clears override; ? shortcut
  doesn't work**
  - daw_ui/src/embed.rs:189-213, daw_ui/src/app.rs:159-167
  - AudioEditor::tick never calls theme::clear(ctx) when config.theme transitions Some ->
    None, and Key::Questionmark is only handled in draw_ui_with, not handle_shortcuts_with.
- **Runtime engine & handle state/audio bugs:**
  - Frozen effect tails on silent layers (runtime/src/graph.rs:753-802): Skipping
    effect.process on muted/zero-gain layers freezes reverb/delay buffers and bursts stale
    tails when unmuted.
  - Global fade_gain clicks beds/stingers (runtime/src/engine.rs:803-808,
    runtime/src/engine.rs:1362-1379): Resuming or switching MAIN_VOICE resets self.fade_gain
    = 0.0 across the whole mix, causing hard dropouts/clicks on playing beds and stingers.
  - decode_wav OOM abort & NaN float PCM poisoning (runtime/src/assets.rs:182-195):
    Pre-allocates Vec::with_capacity(reader.duration() as usize) directly from untrusted
    header bytes and feeds non-finite float samples verbatim into DSP filters.
  - LiveLink unbounded channel, blocking writes under mutex, & thread leak on spawn failure
    (runtime/src/live.rs:39-64, runtime/src/live.rs:90-120): Slow local client grows channel
    unboundedly, stalls Drop, and a write_thread spawn failure leaks accept_thread and the
    bound port.
  - forget_cues duplicate VoiceEnded & cue resurrection (runtime/src/handle/edit.rs:807-824,
    runtime/src/handle.rs:1643-1678): Emits duplicate/triple VoiceEnded and can re-insert a
    deleted cue if VoiceStarted was already queued.
  - publish() reorders SetGraph ahead of stale SetParam across session replacement
    (runtime/src/handle.rs:1936-1955, runtime/src/engine.rs:150-160).
  - restart() skips Command::Stop when self.voices is empty
    (runtime/src/handle.rs:1819-1837): In-flight beds/stingers not yet acknowledged by
    VoiceStarted keep playing into the new session.
  - voice_cue() ignores self.voice_changes (runtime/src/handle.rs:2266-2272): Rapid
    set_state or play_alongside → transition_voice/stop_voice before poll_events drops leave
    fades, rules, and bridges.
  - stop_voice(MAIN_VOICE) removes main voice on audio thread without updating handle
    (runtime/src/handle.rs:893-902, runtime/src/engine.rs:730-741): Silently breaks all
    subsequent main transport commands.
  - Stale CueChanged misattribution in main_changes (runtime/src/handle.rs:1596-1611):
    Matches by (BankId, CueId) without a sequence ID.
  - Jump/Seek with active pickup leaves Role::Entering desynced
    (runtime/src/voice.rs:238-246, runtime/src/engine.rs:858-869).
  - add_banks overwrites/destroys banks when input banks share the same original BankId
    (runtime/src/handle/edit.rs:661-705).
- **file_format export & versioning bugs:**
  - build_export accepts opts.target_sample_rate == 0
    (file_format/src/export/build.rs:37-40, file_format/src/behavior.rs:166-187): Silently
    zeroes every timing value in the export.
  - ExportDiagnostic derives Deserialize with pub code: &'static str
    (file_format/src/diagnostics.rs:10-16): Cannot be deserialized from String, readers, or
    serde_json::Value (breaks reading back .diagnostics.json).
  - ElementKey/ClipKey collide across banks sharing a cue name
    (file_format/src/export/build.rs:256-267): Unlike cue_key, build_layers_for_cue omits
    bank_index/cue_index and uses unescaped : separators.
  - Broken CueRefs in rules, bridges, and state groups are silently dropped/altered without
    diagnostics (file_format/src/export/build.rs:144-158,
    file_format/src/export/build.rs:207-226): Missing state.cue silently turns a Bed state
    into stop the bed.
  - load_project_from_reader accepts incompatible future major versions and keeps old
    version stamps after migration (file_format/src/project/load.rs:11-21).

### Low

- **select_new_mark runs inside the poll_events loop instead of after all SessionUpdated
  events — daw_core/src/handlers/engine_events.rs:26.**
- **new_project does not reset viewport.view_offset_samples —
  daw_core/src/handlers/project.rs:128-139.**
- **Path rebasing/resolution edge cases — daw_core/src/project_util.rs:655-708:
  rebase_project_paths_relative fails if asset_root is relative while paths are absolute;
  resolve_project_paths turns empty  asset paths into root.**
- **parameters::new_label and commands::add_marker generate duplicate names after deletion —
  daw_core/src/handlers/parameters.rs:41-43, daw_core/src/handlers/commands.rs:769-775.**
- **DawState::update_bank desyncs state.banks from state.session.banks, which can panic in
  build_bank_project — daw_core/src/state.rs:480-486,
  daw_core/src/project_util.rs:250-254.**
- **Clicking Remove definition while editing a sibling DragValue immediately re-adds the
  definition on the same frame — daw_ui/src/ui/inspector.rs:2046-2089.**
- **curve_editor panics in f32::clamp if dragged with points outside range or unsorted —
  daw_ui/src/ui/curve_editor.rs:207-218.**
- **Missing denormal flushing in DelayLine and Reverb — runtime/src/dsp.rs:179-226.**
- **paused_below not updated on repeated Pause or cleared on restart() —
  runtime/src/handle.rs:829-833, runtime/src/handle.rs:1819-1860.**
- **step_history (Undo/Redo) doesn't stop non-main voices on removed cues or cancel main
  bridge transitions when the bridge cue is undone — runtime/src/handle.rs:1295-1315.**
- **DefineParameter default changes/removals for unset parameters don't update playing
  beds/stingers or paused main voice gains — runtime/src/handle/edit.rs:385-406,
  runtime/src/engine.rs:651-656.**
- **set_output wraps fade_frames to u32 on large fade_ms, and select_cue accepts nonexistent
  (BankId, CueId) — runtime/src/engine.rs:891, runtime/src/handle/edit.rs:741-753.**
- **Silent u64 / u32 / u8 wraparound in rescale, rescale_params, behavior_from_params, and
  rule_from_json — file_format/src/export/build.rs:236-242,
  file_format/src/behavior.rs:129-187, file_format/src/behavior.rs:263-282.**
