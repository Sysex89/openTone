# Open issues

Known problems and missing pieces, roughly by priority within each group. Remove an entry
when it is fixed; add new ones as they are found.

## Bugs

1. **Bundled `.otex` exports overwrite `clip.name` with the hex asset hash on `Essential`
   banks.** `runtime/src/export.rs` derives `Essential` clip names from the bundled
   `<hash>.wav` path instead of `asset.original_name`, breaking `chosen_clips()` and Live
   Link clip highlighting in the DAW.
2. **"Quantize to Grid" snaps relative `clip.element_offset_samples` as absolute timeline
   timestamps.** `daw/src/ui/context_menu.rs` passes `clip.element_offset_samples` directly
   to `snapper.snap_always`, shifting clips wildly under Beat/Bar snap instead of snapping
   `element.start_time_samples + clip.element_offset_samples`.
3. **`CueGraph::wrap` marks never-played elements at the wrap/jump target as `has_played`,
   skipping clip 0 on their first pass.** `runtime/src/graph.rs` calls `reset_to_position`
   before clearing `pass_active = false`, so jumping forward to an element (or wrapping to
   one skipped on play) starts at `loop_count = 1` and clip 1.
4. **`AudioEngine::fades_out` fades the entire output to silence for stale non-reset
   `SetGraph` commands that `set_graph` discards.** `runtime/src/engine.rs` returns `true`
   in `fades_out` for `!reset && graph.key != current.graph.key`, dipping the whole mix to
   silence before discarding the stale graph.
5. **`CueGraph::reset` never clears DSP effect buffers, and `EffectNode::build` ignores
   initial parameter `Follow` bindings.** Stopping and restarting a cue lets stale reverb
   and delay tails ring out (`runtime/src/graph.rs`), and followed effects start from their
   base setting and sweep over several blocks on cue start (`runtime/src/effect_node.rs`).
6. **`CueGraph::seek` triggers spurious `SwitchFade` from silence on Conditional elements
   and skips initial randomization on Random elements.** `runtime/src/graph.rs` sets
   `pass_active = true` and `has_played = true` in `reset_to_position` before `select`, so
   `update_pass` reports `Pass::Continues` instead of `Pass::Started`.
7. **`SwitchFade` mishandles duplicate `target_clip` entries in `Weighted`/`AllPass`
   mixes.** `runtime/src/graph.rs` yields duplicate clip indices in `SwitchFade::clips()`
   while `ActiveMix::weight_of` returns only the first entry's weight, causing gain jumps or
   drops during switch fades.
8. **Pending stinger in `AudioEngine::stinger` is not cleared when the main voice changes
   cue or is cleared.** `clear_graph`, `set_graph(..., reset: true)`, `start_now`, and
   `hand_over` in `runtime/src/engine.rs` leave a waiting stinger armed against the old
   cue's sample positions.
9. **`AudioEngineHandle::parameters_read()` omits `Jump::condition` parameters.**
   `runtime/src/handle.rs` ignores `cue.jumps[*].condition`, so jump-only parameters are
   missing from `SessionInfo::parameters`, saved test values, and `LiveSnapshot`.
10. **`params_gliding` stays stuck on a stale mid-glide value when a parameter stops being
    read or on session replacement.** `runtime/src/handle.rs` only clears entries on
    `EngineEvent::Param { moving: false }`, which is never emitted on cue transitions away
    from a parameter, live edits removing its last reader, or `unset_parameters()`.
11. **Deleting cues/banks or switching cues leaves stale `pending_cue`/`after_bridge`, and
    stale `CueChanged` events overwrite `active_cue`/`is_playing`.**
    `runtime/src/handle/edit.rs` (`forget_cues`, `select_cue`) and `runtime/src/handle.rs`
    (`step_history`, `poll_events`) do not clear or fence pending transition state.
12. **`Cue::beat_horizon()` ignores jump regions past `duration_samples().max(loop_end)`
    and can overflow `u64` (along with `Layer::duration_samples()`).**
    `runtime/src/cue/cue.rs` and `runtime/src/layer/layer.rs` omit jumps from the beat
    horizon and use unchecked `+ 1` / `+ e.duration_samples`.
13. **`step_history` (Undo/Redo) does not clear `undo_step_open`.** A subsequent edit in
    the same frame after Undo merges into the prior step in `runtime/src/handle.rs`,
    swallowing the restored snapshot.
14. **`publish()` overwrites a queued `SetGraph`/`ClearGraph` in place ahead of later
    `Play`/`Seek` commands.** When `outbox` is backed up in `runtime/src/handle.rs`,
    selecting another cue can end up playing or seeking the newly selected cue.
15. **`SetParameter` allows `±Infinity` on undefined parameters, breaking `LiveClient` JSON
    deserialization.** `runtime/src/handle.rs` only filters `is_nan()`, so `±Inf`
    serializes as JSON `null` in `LiveSnapshot` and is rejected by `daw/src/live_client.rs`.
16. **Non-deterministic cue resolution for duplicate bank/cue names.**
    `daw/src/project_util.rs` and `runtime/src/export.rs` resolve duplicate names via
    `HashMap::values().find(...)`, making rule and state targets depend on hash seed.
17. **`build_export` fabricates a 1-sample loop `(0, 1)` on empty cues (and can overflow
    `u64`), and `cue_max_len` is inflated by past-end clips.**
    `file_format/src/export/build.rs` forces `loop_start + 1` when `loop_end <= loop_start`
    and adds `offset + used_length` even when `offset > element_duration`.
18. **Timeline drags get stuck if released outside the window.** `daw/src/ui/timeline.rs`
    (`handle_drag_and_drop`) only checks `any_released()` inside `if let Some(pos) =
    interact_pos()` with no `!primary_down()` fallback.
19. **`reset_for_new_session` and `UIEvent::CueChanged` leak active drags and open rename
    dialogs across projects/cues.** `daw/src/state.rs` omits `clip_edit`, `mark_drag`,
    `select_new_mark`, and open bank/cue rename dialogs; `daw/src/handlers/engine_events.rs`
    does not clear `state.interaction` on `CueChanged`.
20. **`DawState::select_asset` does not clear layer, marker, jump, or tempo selection.**
    Clicking an asset in `daw/src/state.rs` leaves ruler/track selections active so
    pressing `Delete` deletes the marker/jump/tempo.
21. **Duplicate entries in `state.imported_assets` via re-import + Undo or Relink.**
    `daw/src/ui/asset_browser.rs` (`relist_used_assets`) and `daw/src/handlers/commands.rs`
    (`relink`) do not deduplicate `imported_assets`, causing duplicate rows and egui ID
    collisions.
22. **Edge-case panics and NaN poisoning in DSP and edit APIs.** `DelayLine::new(0)` panics
    on `delay.clamp(1, 0)` (`runtime/src/dsp.rs`); `Follow::value(f32::NAN)` panics on
    1-point curves (`runtime/src/layer/effects.rs`); `SetLayerMix` and `SetLayerEffects`
    allow `NaN` pan/effect values into DSP (`runtime/src/handle/edit.rs`).
23. **Missing audio in imported banks never enters `SessionInfo::missing_files`.**
    `AddBank` in `runtime/src/handle/edit.rs` inserts missing clips without adding their
    paths to `self.missing_files`, so the editor's "Locate…" bar does not appear.
24. **`Waveforms` cache is never cleared on session replacement or bank reload.**
    `daw/src/waveform.rs` retains `Peaks` indefinitely, showing stale waveforms when a WAV
    is updated on disk and reloaded.
25. **`install_session()` / `restart()` does not reset `duck_count`.**
    `runtime/src/handle.rs` leaves a newly loaded or created project ducked if the prior
    session was ducked.
26. **`CompiledConditional::standings()` misreports rules outranked by an earlier
    guaranteed `FirstMatch`, and `LoopCountModulo` ignores `equals >= modulo`.**
    `runtime/src/element/element.rs` reports `DecidedInPlay` instead of `Outranked` /
    false.
27. **`LiveClient` disconnects on multi-byte UTF-8 split across 200 ms timeout and has
    unbounded line reads; `LiveSnapshot` reports `playing: true` for paused non-main
    voices.** (`daw/src/live_client.rs`, `runtime/src/handle.rs`)
28. **Minor editor/IO edge cases:** `commands::delete_track` leaves `selected_layer_id`
    stale (`daw/src/handlers/commands.rs`); "Rename Bank" accepts empty names
    (`daw/src/ui/bank_browser.rs`); `format_time` / `format_time_ruler` can print `:60` at
    minute boundaries (`daw/src/utils/time_format.rs`); `RecentProjects::write` fails on
    bare relative filenames (`daw/src/recent.rs`); `status_panel.rs` mishandles
    `sample_rate == 0` when rescaling `snap_interval_samples`; `project_util.rs` uses
    unchecked `link + 1`.
