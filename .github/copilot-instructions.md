# openTone AI Coding Agent Instructions

Concise, project-specific guidance for AI assistants working in this repo. Focus on real architectural facts—avoid speculative redesigns unless explicitly asked.

## 1. Workspace & Crates
Rust cargo workspace (root `Cargo.toml`) with 3 crates:
- `runtime/`: real-time audio engine (cpal + ringbuf + resampling + asset mgmt). Embeddable; provides `start_audio_engine()` and message-based control.
- `daw/`: egui/eframe desktop authoring tool driving the engine by sending `EngineMessage`s and reacting to `UIEvent`s.
- `file_format/`: placeholder for future serialization/export (currently empty).

Always keep engine thread real-time safe: NO blocking, avoid allocations inside `process_block` except short-lived per-clip temp buffers already present.

## 2. Core Runtime Architecture
Primary file: `runtime/src/engine.rs`.
Key enums & structs:
- `EngineMessage` (UI -> engine) and `UIEvent` (engine -> UI) via lock-free ring buffers (`HeapRb`). Add new control flows by extending these enums (update both producer & consumer sides and UI handlers in `daw/handlers/engine_events.rs`).
- Hierarchy (new system): `Session` → `Bank` → `Cue` → `Layer` → `Element` → `Clip`. Info mirrors: `SessionInfo`, `BankInfo`, `CueInfo`, `LayerInfo`, `ElementInfo`, `ClipInfo` for UI.
- Legacy compatibility: engine still maintains a parallel "legacy" cue struct (`LegacyCue`) used for active playback; newer hierarchical edits must eventually sync (currently partial; selecting cues sets `current_cue_id` but playback still uses legacy layers/elements).

Audio mixing loop: `AudioEngine::process_block()` performs:
1. Drain & apply pending `EngineMessage`s (mutating playback state, session/bank/cue hierarchy, asset loads, structural edits, transport control, seeking).
2. Mix active clips per layer/element respecting element behavior (currently simple selection logic via `element.get_active_clip_index`).
3. Resample each clip (rubato `SincFixedIn`) into output, track RMS for volume meters, push `UIEvent::UpdatePlayhead` and `UIEvent::VolumeUpdate`.

Real-time considerations:
- Asset loading (disk IO) happens before clip insertion (outside audio callback) via `AssetManager::get_or_load` triggered by message; inside callback only uses prepared `SharedClipData`.
- Per-block temp buffer `temp_resampler_output` is stack-allocated each clip iteration; keep it small; if adding processing, reuse buffers or preallocate in clip struct.

## 3. DAW (egui) Structure
Entry: `daw/src/main.rs` → `DawApp` (`daw/src/app.rs`). Update loop:
1. Poll engine events via `handle_engine_events` (updates `DawState`).
2. Render panels: `StatusPanel`, `BankBrowser`, `AssetBrowser`, `ContextMenu`, `TransportControls`, `Timeline`.
Timeline (`ui/timeline.rs`): draws tracks from current cue (`DawState.current_cue()`), manages selection, multi-select (`selected_element_ids`), drag/drop, element resize, clip stacking lanes, and playhead line. Zoom & pan via `viewport.zoom` + `view_offset_samples` (conversion helpers in `utils/coordinates.rs`).

Bank & Cue selection: state tracks `current_bank_id`/`current_cue_id`; engine sends `SessionUpdated` after structural changes. Prefer using `SessionUpdated` instead of relying on legacy `CueUpdated` (now mostly unused).

## 4. Message/Event Workflow
When adding features:
- Define new `EngineMessage` variant (runtime side handles in message loop). Maintain grouping comments (session management, cue management, etc.).
- If UI needs feedback, emit a new or existing `UIEvent` after state change; add handling in `engine_events.rs` to mutate `DawState`.
- For structural hierarchy changes (banks, cues, layers, elements), call `send_session_update()` to push a fresh `SessionInfo` snapshot (single source of truth for UI lists).

Transport semantics (current):
- `Play` sets `is_playing` true; `Pause` false; `Stop` also resets playhead & clip state.
- `Seek(position_samples)` resets clip resampler consumption indexes based on sample-rate ratio.

## 5. Element & Clip Semantics
Element playback modes (`ElementType`) determine active clip(s); currently implemented types likely include Sequential/RoundRobin/Random (check `element.rs`)—Crossfade placeholder allows multiple simultaneous clips. Adding new behavior: extend playback decision logic in `element.get_active_clip_index` and adapt mixing loop if multiple concurrent clips are needed.

Clip time math: absolute clip start = `element.start_time_samples + clip.element_offset_samples`. Length derived from source length / resample ratio. Seek logic recomputes consumed input frames using ratio to align with output timeline.

## 6. Adding Audio Features Safely
- Avoid allocating in `process_block`: if new effect needs state, store preallocated buffers on clip/element/layer structs.
- If a feature requires heavy preparation (FFT, file IO), trigger via message, prepare on non-RT path, then reference inside callback.
- For new metering or visualization, accumulate metrics during mixing and extend `VolumeUpdate` or create a new event.

## 7. Asset Handling
`AssetManager` caches loaded WAVs (`SoundSource`) keyed by path string. Converts i16 samples → deinterleaved f32 channel vectors once. Reuse shared data via `Arc<SharedClipData>` inside each `SoundClip` for zero-copy mixing. When implementing new formats, add loaders producing same deinterleaved structure.

## 8. Conventions & Patterns
- UI never holds & mutates engine structs directly; always communicates via messages (`AudioEngineHandle::send`).
- State syncing strategy: push full `SessionInfo` snapshots instead of granular diff events (simplifies UI). Avoid adding many fine-grained events unless performance becomes an issue.
- IDs are `u64` monotonic counters per scope (layer, element, clip). Duplication operations allocate a fresh ID and shallow-copy structural fields but NOT clip audio (clips not copied yet—explicit behavior).
- Stereo output assumed (2 channels) in engine; if expanding channel count, audit hard-coded `output_channels = 2` and lane mixing.

## 9. Build & Run
Common commands (see also `CLAUDE.md`):
- Build workspace: `cargo build`
- Run DAW (debug): `cargo run --bin daw`
- Run DAW (release for audio perf): `cargo run --release --bin daw`
- Lints/format: `cargo clippy` / `cargo fmt`

On Windows (current workspace OS), egui window hides console in release via `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`.

## 10. Known Transitional Areas / Caution
- Dual hierarchy: legacy `cue` vs new `Session` hierarchy—future refactor should eliminate duplication. When adding features prefer new hierarchy & ensure `send_session_update()` keeps UI accurate.
- Seeking & element type changes reset internal indices—maintain this behavior to avoid desync.
- Timeline seeking from ruler not yet wired (comment near end of `timeline.rs`); implementing requires sending `EngineMessage::Seek` from that interaction path.

## 11. Extending Export / File Format
`file_format` crate empty—when implementing serialization, mirror `SessionInfo` structure; keep runtime-only fields (buffers, resamplers) out of serialized schema.

---
Feedback welcome: identify unclear areas (e.g., element behaviors, session sync, resampler lifecycle) and request deeper docs before large changes.
