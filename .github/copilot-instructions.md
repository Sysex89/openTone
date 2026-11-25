# Regxis AI Coding Agent Instructions

Concise, project-specific guidance for AI assistants working in this repo. Focus on real architectural facts—avoid speculative redesigns unless explicitly asked.

## 1. Workspace & Crates
Rust cargo workspace (root `Cargo.toml`) with 3 crates:
- `runtime/`: real-time audio engine (cpal + ringbuf + rubato). Embeddable; provides `start_audio_engine()` and message-based control.
- `daw/`: egui/eframe desktop authoring tool driving the engine by sending `EngineMessage`s and reacting to `UIEvent`s.
- `file_format/`: editable project format (`.rgxproj`, JSON, versioned with migrations) and the optimized runtime export (`.otex`, bincode) plus export diagnostics.

Always keep the engine thread real-time safe: no disk IO, no blocking, and avoid allocation inside the audio callback.

## 2. Core Runtime Architecture
Primary file: `runtime/src/engine.rs`.
- `EngineMessage` (UI -> engine) and `UIEvent` (engine -> UI) travel over lock-free ring buffers (`HeapRb`). A third ring returns retired objects (`Garbage`, e.g. a replaced `Session`) so they are freed on the UI thread (`AudioEngineHandle::collect_garbage`, called once per UI frame).
- Hierarchy: `Session` → `Bank` → `Cue` → `Layer` → `Element` → `SoundClip`. UI mirrors: `SessionInfo`, `BankInfo`, `CueInfo`, `LayerInfo`, `ElementInfo`, `ClipInfo`. `SessionInfo::active_cue` is the cue the engine plays/edits.
- The engine renders stereo into a reusable mix buffer, then maps it to the device's channel count and sample format (`process_block_typed`).

Per block (`render`):
1. Drain `EngineMessage`s; structural changes set a flag and one `SessionUpdated` snapshot is sent at the end.
2. For each layer (gain from volume/pan, silenced by mute or another layer's solo) and element, `Element::prepare_mix_set` picks the active clip(s) and weights; `SoundClip::render_into` resamples and mixes without allocating.
3. Advance the playhead, wrap the cue loop (marking a new element pass), push `UpdatePlayhead` and `VolumeUpdate`.

Anything heavy happens on the UI thread via `AudioEngineHandle`:
- `build_clip` / `load_clip` decode audio (cached by `AssetManager`) and build the clip + resampler, then send `EngineMessage::AddClip`.
- `replace_session` swaps in a fully built `Session` (project load).

## 3. DAW (egui) Structure
Entry: `daw/src/main.rs` → `DawApp` (`daw/src/app.rs`). Update loop:
1. `handle_engine_events` updates `DawState`, advances pending asset drops, collects garbage.
2. Panels: `StatusPanel` (new/save/load/export, snap, status message), `BankBrowser`, `AssetBrowser`, `ContextMenu`, `TransportControls`, `LayerMixer` (per-track M/S/volume/pan), `Timeline`.

Selection: `DawState.current_bank_id/current_cue_id`. When the UI selects a cue it sends `SelectCue`. `DawState::update_session` keeps a still-valid UI selection, otherwise adopts `SessionInfo::active_cue`; loop settings always mirror the selected cue.

Asset drops: onto an element → `load_clip` into it. Onto empty space → `AddElementToCue` (and `AddLayerToCue` if needed) and a `PendingDrop` that loads the clip once a `SessionUpdated` shows the new element (IDs are engine-assigned; never predict them).

Project IO lives in `daw/src/project_util.rs` (`build_project_from_state`, `build_session_from_project`) and `daw/src/ui/status_panel.rs`.

## 4. Message/Event Workflow
When adding features:
- Add an `EngineMessage` variant and handle it in `AudioEngine::handle_messages`. If it needs heavy preparation, build the data on the UI side (see `AddClip`, `ReplaceSession`) and send it ready to use.
- For structural changes set `needs_session_update = true` so the UI gets a fresh `SessionInfo` (single source of truth for UI lists). Avoid fine-grained events unless performance requires them.

Transport semantics:
- `Play` resumes from a paused/seeked position, otherwise restarts the cue; `Pause`; `Stop` resets playhead and element state.
- `Seek(position)` retimes clip resampler positions.
- `SelectCue` stops the previous cue.

## 5. Element & Clip Semantics
`ElementType`: Sequential (advance, hold last), RoundRobin (wrap), Random (no immediate repeat), Crossfade (weighted mix of adjacent clips over the element span), Conditional (rules compiled from `behavior_params`).

Clip choice advances once per *pass*: when the playhead enters the element after having played it, including when the cue loop wraps (`Element::begin_new_pass`). Seeks inside an element do not advance it. `Element::behavior_params` keeps the export-format JSON so the editor can round-trip it (`file_format::behavior`).

Clip time math: absolute clip start = `element.start_time_samples + clip.element_offset_samples`; output length = `SoundClip::output_len()` (at the engine rate). Clips are cut at the element end.

## 6. Adding Audio Features Safely
- Preallocate per-clip/element/layer buffers (see `SoundClip::scratch` / `resampled_buffer`), never `unwrap` in the callback.
- For new metering, accumulate during mixing and extend `VolumeUpdate` or add an event.

## 7. Asset Handling
`AssetManager` (owned by `AudioEngineHandle`) caches decoded WAVs by path as `Arc<SharedClipData>`: de-interleaved f32 (8/16/24/32-bit int, 32-bit float; up to `MAX_CLIP_CHANNELS`). New formats should produce the same structure.

## 8. Conventions & Patterns
- UI never mutates engine structs directly; always `AudioEngineHandle::send` (or the handle helpers above).
- IDs are `u64`. Bank IDs (per session) and cue IDs (per bank) come from counters and are never reused; layer/element/clip IDs come from per-cue counters.
- Duplicating an element copies structure and behavior params but not clips.
- Project files store sample positions at the project sample rate; loading rescales to the device rate.

## 9. Commits & Pull Requests
- Never add by-lines to commit messages or PR descriptions: no `Co-Authored-By:` / `Signed-off-by:` trailers, no "Generated with ..." footers, no session links or tool attribution. Write only the summary and body describing the change.

## 10. Build & Run
- Linux needs ALSA headers: `libasound2-dev` + `pkg-config`.
- Build workspace: `cargo build`; tests: `cargo test --workspace` (CI runs both).
- Run DAW: `cargo run --bin daw` (use `--release` for audio performance).
- Lints/format: `cargo clippy` / `cargo fmt`.

On Windows the egui window hides the console in release via `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`.

## 11. Known Gaps
- The runtime cannot load `.otex` exports yet.
- Engine message handling and `SessionInfo` snapshots still allocate on the audio thread (small, but not zero).
  Branch `runtime-v2-sketch` holds an early prototype of the intended fix: a control thread that builds immutable snapshots and an audio thread that only plays them (not wired into the DAW).
- `daw/src/backupmain.rs` and runtime modules `element/behaviors`, `clip/`, `bank/loader.rs`, `session/project.rs` are not wired in.
