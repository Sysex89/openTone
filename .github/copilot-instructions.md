# Regxis AI Coding Agent Instructions

Concise, project-specific guidance for AI assistants working in this repo. Focus on real architectural facts—avoid speculative redesigns unless explicitly asked.

## 1. Workspace & Crates
Rust cargo workspace (root `Cargo.toml`) with 5 crates (plus `xtask` for CI):
- `runtime/`: real-time audio engine (cpal + ringbuf + rubato). Embeddable; provides `start_audio_engine()`, message-based control and `load_export()` for runtime exports. Depends on `file_format` for the export model.
- `daw_core/`: the authoring tool without its window: `DawState`, and the handlers that drive the engine by sending `EngineMessage`s and reacting to `UIEvent`s. No egui; file dialogs are asked of the host through `dialogs::FileDialogs`.
- `daw_ui/`: the embeddable `egui` panels over `daw_core` (no `eframe`, `rfd`, or windowing backend). Each panel exposes `show_contents` for host docks/tabs plus a root-panel `show` wrapper; `daw_ui::app` exposes composable `tick`, `handle_shortcuts_with`, `show_timeline_pane`, `show_overlays`, and `draw_ui` / `draw_ui_with`; `daw_ui::AudioEditor` (`embed.rs`) is the high-level embedder facade with host-managed `file_format::Project` snapshots, portable relative `asset_root` rebasing, and per-context `Theme::from_visuals`.
- `daw_app/`: the standalone desktop host (binary `daw`) over `daw_ui`: `eframe` window (`DawApp`), `rfd` dialogs (`SystemDialogs`), and OS workarounds (`platform.rs`).
- `file_format/`: editable project format (`.rgxproj`, JSON, versioned with migrations) and the runtime export (`.otex`: a magic/version header then postcard, which is not self-describing, so any change to the export model needs a new major `CURRENT_EXPORT_VERSION`; names of banks, cues, layers and elements are kept unless `include_debug_names` is off; `export::bundle` copies the audio into `<name>_assets` beside it) plus export diagnostics. Sample positions in an export are at its `sample_rate`; `runtime/src/export.rs` rescales them to the engine rate.

Always keep the audio thread real-time safe: no disk IO, no blocking, no allocating or freeing memory. `runtime/tests/realtime.rs` enforces this with a counting allocator; extend its scenario when you add an engine path.

## 2. Core Runtime Architecture
Two sides, connected by lock-free ring buffers (`HeapRb`):
- **Handle** (`runtime/src/handle.rs`, `AudioEngineHandle`, lives on the UI thread): owns the editable model `Session` → `Bank` → `Cue` → `Layer` → `Element` → `Clip`. `send(EngineMessage)` applies edits to it immediately and queues `UIEvent::SessionUpdated` (UI mirrors: `SessionInfo`, `BankInfo`, `CueInfo`, `LayerInfo`, `ElementInfo`, `ClipInfo`; `SessionInfo::active_cue` is the cue being played and edited). After each edit it compiles the active cue into a `CueGraph` and sends it to the audio thread. `poll_events()` (once per UI frame) returns `UIEvent`s, adds finished background loads, frees retired graphs, flushes queued commands and closes the current undo step.
- **Audio thread** (`runtime/src/engine.rs`, `AudioEngine`): plays the current `CueGraph`. Commands: `SetGraph`, `ClearGraph`, `Play`, `Pause`, `Stop`, `Seek`, `SetParam`, `StartPreview`, `StopPreview`. Sends `EngineEvent::Playhead` and `PreviewEnded`. Replaced graphs and finished preview sounds go back through a garbage ring (`Garbage`) to be freed by the handle; the handle keeps at most `MAX_IN_FLIGHT` of them out so that ring never fills, and coalesces unsent graphs and preview commands under backpressure.
- **Behavior feedback**: each `ElementState` remembers the `ElementActivity` (pass number, bitmask of the clips it chooses now) it last reported; `ElementState::show` sends `EngineEvent::Activity` (keyed by cue and element) only when that changes, from rendering, seeks and `NextPass`. Throwing a graph's state away (stop, another cue, a reset) first reports its elements idle (`forget_activity`); adopting it on an edit reports nothing. The handle keeps the latest per element (`element_activity`), dropping those of deleted elements; the editor copies the current cue's into `DawState::element_activity` each frame. Choices are judged once per block, at its first frame (or the element's start, if it begins inside the block).
- **Auditioning**: `AudioEngineHandle::preview(path)` plays a file from its start over the cue, whatever the transport does (loading it in the background first if no clip holds it); `stop_preview`, `previewing`. The handle keeps the last previewed sound so replaying it is instant.
- **Render graph** (`runtime/src/graph.rs`): flat arrays of layer, element and clip nodes plus per-element playback state (`ElementState`: current clip, pass count, random seed), smoothed layer gains and the values of the engine parameters the cue's rules read. A new graph of the same cue adopts the old one's state by ID (`adopt_state`), so edits never interrupt playback; a different cue (or `reset`) stops and rewinds.

Per block (`AudioEngine::render`, at most `MAX_BLOCK_FRAMES` per step): apply commands; split the block at the loop end so the loop wraps on the exact frame (`CueGraph::wrap` marks a new element pass); for each layer, each element picks its clip(s) (`ElementState::select`), clips are summed into a layer bus, and the bus is mixed in at the layer gain, which glides (5 ms one-pole) towards its target. Clips are plain reads from audio already at the engine rate: no per-clip state. Output is mapped to the device's channel count and sample format (`process_block_typed`).

`create_engine(rate, channels)` returns a handle and an engine without starting a thread or device; tests and offline rendering call `AudioEngine::process_block` directly.

## 3. DAW (egui) Structure
Entry: `daw_app/src/main.rs` → `DawApp` (`daw_app/src/app.rs`) → `daw_ui::app::draw_ui_with`. Update loop:
1. `handle_engine_events` polls the handle, updates `DawState`, advances pending asset drops and finishes a background project load (`finish_project_load`).
2. `handle_shortcuts` (Ctrl+S, Ctrl+Shift+S, Ctrl+Z, Ctrl+Shift+Z / Ctrl+Y, Space play/pause, Home / Enter return to start, Delete / Backspace delete the selection, Ctrl+D duplicate it). It runs before the panels so a focused button never also gets Space or Enter, and stands aside only while a text field has focus. The actions shared with buttons and menus are in `handlers/commands.rs`. `ui/shortcuts.rs` lists every keyboard and mouse shortcut for the `?` overlay: update it with them.
3. Panels: `StatusPanel` (new/save/save as/load/export, undo/redo, snap, status message), `BankBrowser` (banks and cues, bank import/export, load/unload), `AssetBrowser`, `Inspector` (selected element's name and behavior settings, selected clip's gain, engine parameter test values), `ContextMenu` (right-click menu chosen by `MenuTarget`: empty track space at a time, element and its selection, clip, ruler), `unsaved_prompt::show` (the "save changes?" modal), `TransportControls`, `LayerMixer` (per-track name, M/S/volume/pan, move up/down, delete), `Timeline`.

Names the engine owns (elements, layers) are edited with `ui::name_field::name_field`: it edits a draft in egui memory and returns the name once, on Enter or focus loss (Escape abandons it), so a rename is one message and one undo step.

One frame is `daw_ui::app::draw_ui(state, engine, dialogs, ui)`, drawn into the window's root `Ui` (egui 0.37: `eframe::App::ui`, panels are `egui::Panel::left/right/bottom(..).show(ui, ..)`); `daw_ui/tests/ui.rs` drives it without a window (egui_kittest `build_ui_state`), clicking controls by label and checking the engine's session. Extend it when adding controls. Icons are Lucide SVGs (ISC/MIT, `resources/icons/lucide`, with its LICENSE and README) drawn through `ui/icons.rs` (`Icon::button` names icon-only buttons for screen readers and tests); never use emoji or symbol characters as icons, and add new icons from Lucide the way its README says. egui bundles no emoji fonts, and the test harness panics on any glyph missing from the fonts. New menus (egui `Area`s) take a few frames to appear, and a wheel notch arrives over ~0.1 s of frames (`smooth_scroll_delta`): run enough steps in tests.

Timeline view (`ui/timeline_navigation.rs`, state in `ViewportState`): vertical wheel/touchpad movement, Ctrl+wheel and pinch zoom around the pointer (`exp(delta * WHEEL_ZOOM_PER_POINT)`, ~10% per 40-point notch); horizontal movement (egui turns Shift+wheel into it) and middle-drag scroll. `zoom_to_fit` fits the cue's content; `follow_playhead` turns the page only when the playhead moves out of view from a visible position, so zooming or scrolling away is never undone. `Timeline::show` allocates the timeline rectangle once (ruler plus tracks), inside the asset drop zone; drawing, input and drops all use it. Tracks start below the ruler: use `y_to_track_index` / `track_top_y` with `ruler_height` for any track math.

Selection: `DawState.current_bank_id/current_cue_id`. When the UI selects a cue it sends `SelectCue`. `DawState::update_session` keeps a still-valid UI selection, otherwise adopts `SessionInfo::active_cue`; loop settings always mirror the selected cue.

Waveforms (`daw_core/src/waveform.rs`): `Peaks` holds min/max per 64-frame block and coarser levels (×4 each); `range` covers a pixel column exactly at its 64-frame blocks with a few lookups per level. `Waveforms` computes them on background threads, once per asset ID, from the audio in the engine's session (`update_waveforms` in `app.rs`, each frame, for the current cue); the timeline draws one min/max line per pixel column, scaled by clip gain, at the audio's true level. A clip plays its audio from frame 0.

Files dropped from the file manager (`raw.dropped_files`) go through `asset_browser::import_paths` (folders add their `.wav` files), like the Import dialog. winit 0.30 reports no drop position, and no drops at all on Wayland: `OPENTONE_X11=1` runs the editor through XWayland (`platform.rs`, `main.rs`).

Clip drags (`drag_drop::plan_clip_drop`, used by both the drag preview and the release): onto another element moves the clip into it; otherwise it stays in its element, stopping at an edge when pulled past it by up to `clip_magnet_px`, and stretching the element beyond that (never into the next element on the track; a left stretch shifts the other clips' offsets). Drag offsets are measured from `press_origin`, since egui reports a drag only after the pointer has moved a few pixels.

Asset drops: onto an element → `load_clip` into it (loads in the background; failures arrive as `UIEvent::ClipLoadFailed`). Onto empty space → `AddElementToCue` (and `AddLayerToCue` if needed) and a `PendingDrop` that loads the clip once a `SessionUpdated` shows the new element (IDs are engine-assigned; never predict them).

Project IO lives in `daw_core/src/project_util.rs` (`build_project_from_state`, `build_bank_project`, `build_session_from_project`) and `daw_ui/src/ui/status_panel.rs`. Loading parses the file on the UI thread, builds the session on a background thread with `AudioEngineHandle::loader()`, and hands it over with `replace_session`. A bank file (`.rgxbank`) is a project file holding one bank; importing one builds its session the same way and adds its banks with `AddBank`. Save writes to `Session::project_path` when it is known; Save As always asks.

## 4. Message/Event Workflow
When adding features:
- Add an `EngineMessage` variant and handle it in `AudioEngineHandle::apply_edit` (edits) or map it to a `Command` (transport). Anything the audio thread needs must be in the `CueGraph`, built in `CueGraph::build`.
- Edits queue one `SessionUpdated` (single source of truth for UI lists). Avoid fine-grained events unless performance requires them.
- Classify the new message in `undo_scope` (`handle.rs`): undoable edit (optionally with an `UndoKey` so a run of them, e.g. a drag, is one step), history-clearing, or neither.

Undo: the handle snapshots the session before each undoable edit (`record_undo`, at most `MAX_UNDO_STEPS`). Edits sent between two `poll_events` calls form one step; so do same-key edits within a second, and edits announced with `continue_undo_step` (the stages of an asset drop). `Undo`/`Redo` swap snapshots in, keep `project_path` and each bank's loaded state, and stay on the active cue if it still exists. Undo rewinds the ID counters with the session.

Unsaved changes: every undoable edit gives the session a new `version`; snapshots keep theirs, so undo and redo restore it. `SaveProject`, `NewProject` and `ReplaceSession` record the saved version, and `AudioEngineHandle::is_modified` / `SessionInfo::modified` compare the two (undoing back to the save makes the session unmodified). The editor shows it in the window title and status bar, and `ui/unsaved_prompt.rs` asks "save changes?" before New Project, Load Project and closing the window (`intercept_close` cancels the close and asks).

Engine parameters (`runtime/src/session/parameter.rs`): `Session::parameters` holds definitions by name (`ParameterDef`: default, min, max), set with the undoable edit `DefineParameter` (`None` removes one). `SetParameter` / `AudioEngineHandle::set_parameter` store a value by name in the handle (kept in the defined range) and send it to the audio thread; `ResetParameter` forgets it. `ExternalParamCmp` rules read the set value, or else the default (0 without a definition); graphs are built with these values, so a definition edit reaches the audio thread with the next graph. Set values are not edits and not undone; `ReplaceSession` and `NewProject` forget them. `SessionInfo::parameters` lists every parameter defined or read by a rule (`ParameterInfo`). Definitions are saved in `ProjectSession::parameters` and exported in `RuntimeSession::parameters`; the editor's test values (`AudioEngineHandle::parameters_set`) are saved in `UiState::parameter_values` and count as unsaved changes (`unsaved_prompt::is_modified`, against `DawState::saved_parameter_values`). A bank file keeps the definitions its rules read; importing it adds those not yet defined.

Duplicating (`DuplicateElementInCue`) puts the copy on the original's layer, `offset_samples` after it (by default its length, so right after it); `commands::duplicate_selection` offsets every copy by the span of the selection.

Transport semantics:
- `Play` continues from the current playhead (after `Pause`, `Seek` or `Stop`); `Pause`; `Stop` rewinds to 0 and resets element state.
- `Seek(position)` moves the playhead; landing inside an element does not start a new pass.
- `SelectCue`, `ReplaceSession` and `NewProject` stop and rewind.
- With looping on, a playhead at or past the loop end jumps to the loop start.

## 5. Element & Clip Semantics
`ElementType`: Sequential (advance, hold last), RoundRobin (wrap), Random (no immediate repeat), Crossfade (weighted mix of adjacent clips over the element span), Conditional (rules compiled from `behavior_params`).

Clip choice advances once per *pass*: when the playhead enters the element after having played it, including when the cue loop wraps (`CueGraph::wrap`). Seeks inside an element do not advance it. Random choices (Random elements, `RandomChance` rules) are drawn once per pass from a seed that differs per run, per graph and after each stop; `AudioEngineHandle::set_random_seed` makes them repeatable. `Element::behavior_params` keeps the export-format JSON so the editor can round-trip it (`file_format::behavior`); `set_behavior_params` (message: `SetElementBehaviorParams`) compiles conditional rules and the crossfade `curve` (`Linear` or `EqualPower`). `PlayheadRange` bounds are timeline samples: rescale them with `file_format::behavior::rescale_params` wherever positions are rescaled. Crossfade weights are computed per sample.

Clip time math: absolute clip start = `element.start_time_samples + clip.element_offset_samples`; length = `Clip::len_samples()` (at the engine rate). Clips are cut at the element end. Clip gain is linear in the model and set in decibels (`SetClipGain`). Silence (−∞ dB) is saved as `ProjectClip::silent` (JSON has no infinity) and exported as −∞.

Missing audio: a project clip whose file cannot be read is loaded as `Clip::missing` (no audio, same path, offset and length), so saving keeps it. Bank audio loads that fail put the path in `SessionInfo::missing_files` (only while some clip uses it); `RelinkAudio { from, to }` repoints every clip of a file and loads it (undoable). The editor draws missing clips red and relinks through `commands::relink`, which also relinks other missing files found by name in the chosen file's folder.

Banks: `Clip::data` is `None` while its bank is unloaded (the clip keeps its place and length and plays silence). `UnloadBank` drops the bank's audio, also from undo snapshots; `LoadBank` reads it back on the load queue and sends `BankLoaded` when done. The bank of the active cue cannot be unloaded, and `SelectCue` loads the bank it needs. `BankInfo::memory_usage` is the bytes of audio the bank holds.

## 6. Adding Audio Features Safely
- Size every buffer the audio thread uses when the graph or engine is built; render code may only index and write into them. Never `unwrap` in the callback.
- Audio-thread state that must survive edits belongs in the graph next to `ElementState` / `layer_gains` and must be carried over in `adopt_state`.
- Values the UI needs from the audio thread go out as small `EngineEvent`s (no heap data).

## 7. Asset Handling
`runtime/src/assets.rs`. `AudioData` is de-interleaved f32 at the engine rate, one or two channels (sources with more keep their first two). `load_wav` decodes 8/16/24/32-bit integer and 32-bit float WAV and converts the rate once, offline, with rubato's `Fft` resampler (`process_all`: delay-compensated; exact length `converted_len`); same-rate audio is untouched. `AssetLoader` (cheap to clone, any thread) shares loaded audio by path through weak references, so audio is freed once no clip uses it. `LoadQueue` runs loads on up to four worker threads for `AudioEngineHandle::load_clip` and bank loading. New formats should produce `AudioData`.

## 8. Conventions & Patterns
- UI never mutates engine structs directly; always `AudioEngineHandle::send` (or the handle helpers above).
- IDs are `u64`. Bank IDs (per session) and cue IDs (per bank) come from counters and are not reused (except after an undo, which rewinds them); layer/element/clip IDs come from per-cue counters.
- Duplicating an element or a cue copies its clips too (they share audio).
- Project files store sample positions at the project sample rate; loading rescales to the device rate.

## 9. Commits & Pull Requests
- Never add by-lines to commit messages or PR descriptions: no `Co-Authored-By:` / `Signed-off-by:` trailers, no "Generated with ..." footers, no session links or tool attribution. Write only the summary and body describing the change.

## 10. Build & Run
- Linux needs ALSA headers: `libasound2-dev` + `pkg-config`.
- Build workspace: `cargo build`; run the DAW: `cargo run --bin daw` (use `--release` for audio performance).
- CI runs locally: `cargo xtask ci` checks formatting, runs clippy with warnings as errors, builds all targets and runs the tests. Run it before pushing; all four steps must pass. `cargo xtask fix` applies rustfmt and clippy's automatic fixes. The GitHub workflow runs the same command but only on manual dispatch.
- Optional pre-push hook: `git config core.hooksPath .githooks`.
- Open issues are tracked in `ISSUES.md`; update it when fixing or finding one.

On Windows the egui window hides the console in release via `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`.

## 11. Known Gaps
See `ISSUES.md` at the repository root (bugs, missing features, housekeeping).
