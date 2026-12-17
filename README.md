# openTone

Adaptive audio engine and desktop editor written in Rust.

openTone consists of a real-time audio runtime (`opentone_runtime`, built on
`cpal`) and an `egui` authoring tool (`daw`) for interactive music, ambience
beds, stingers, and sound effects. The editor runs standalone or embedded in
another `egui` app.

## What it does

- Sessions organized into banks, cues, layers (tracks), elements, and clips
- WAV and Ogg Vorbis audio loading
- Conditional elements driven by game parameters (immediate crossfade or
  next-pass switching) and weighted/shuffle/no-repeat random elements
- Parameter-gated jump regions inside cues
- Cue transitions synced to markers, beats, bars, loop end, or cue end, with
  fade tails, pickups, bridge cues, and resume-position entry
- 64-voice mixer (16 voices reserved for music/beds/stingers, 48 for SFX with
  per-cue voice limits, stealing, cooldowns, and pitch/gain scatter)
- Named mixer buses with per-bus volume, mute, and nested dialogue ducking
- Track volume curves and per-track effects (LPF, HPF, 3-band EQ, delay,
  reverb), all automatable by parameters
- State groups, labelled parameters, parameter smoothing, and bank load
  priorities (`Essential`, `Background`, `On demand`)
- Live link from a running game to the editor on localhost

## Building

Requires stable Rust (edition 2024). On Linux you'll need the ALSA headers and
`pkg-config`:

```sh
sudo apt-get install libasound2-dev pkg-config
```

Build and run:

```sh
cargo run --bin daw            # run the editor (use --release for audio performance)
cargo test --workspace         # run the test suite
```

Both the editor and runtime still start without an audio device (playback is
silent).

WAV and Ogg Vorbis files or folders can be dropped onto the editor window from
a file manager. Dropping onto a track places them there; dropping anywhere else
adds them to Assets. On Wayland, run through XWayland if you need drag and drop
(`winit` doesn't report Wayland drop coordinates):

```sh
OPENTONE_X11=1 cargo run --bin daw
```

## Using the runtime

In the editor, **Export Runtime** writes a `.otex` file and a sibling
`<name>_assets/` folder. Keep them together and load the `.otex` file with
`opentone_runtime::load_export`:

```rust
use std::path::Path;
use opentone_runtime::EngineMessage;

let mut engine = opentone_runtime::start_audio_engine();
let export = opentone_runtime::load_export(Path::new("music.otex"), &engine.loader())?;
let cue = export.cue("Level 1", "Theme").or(export.first_cue);

engine.replace_session(export.session, cue);
engine.send(EngineMessage::Play);
engine.set_parameter("tension", 0.8);
```

Call `engine.poll_events()` regularly (once per frame in a game loop) to drain
`UIEvent`s (`MarkerReached`, `Beat`, `Looped`, `Jumped`, `CueEnded`,
`CueChanged`, `VoiceStarted`, `VoiceEnded`, `BankLoaded`) and keep live link
going if `engine.enable_live_link(port)` is enabled.

The rest of the `AudioEngineHandle` API:

- Parameters: `set_parameter` glides at the parameter's configured ramp rate;
  `set_parameter_now` jumps immediately; `set_parameter_label` sets a named
  value.
- Transitions and states: `transition_to(bank_id, cue_id)` follows cue and
  pair transition rules; `set_state("Music", "combat")` switches voices by
  state group.
- Voices and SFX: `MAIN_VOICE` is the primary music voice. `play_alongside`
  starts a bed, `play_stinger` triggers a synced one-shot, and
  `play_sfx(bank_id, cue_id, PlayOptions::default())` plays a sound effect.
  Control individual voices with `transition_voice`, `stop_voice`, and
  `stop_voice_immediate`.
- Buses and ducking: `set_bus_volume`, `set_bus_mute`, and nestable `duck()` /
  `unduck()`.
- Bank loading: `Essential` banks load during `load_export`; `Background` banks
  stream after `replace_session`; `On demand` banks load via
  `EngineMessage::LoadBank(id)` (or when first played) and unload with
  `EngineMessage::UnloadBank(id)`.
- Inspection: `find_element`, `chosen_clips`, and `playhead(voice)`.

Exports are versioned; exports from an older major version are rejected and
need to be re-exported.

To audition an export from the command line:

```sh
cargo run -p opentone_runtime --release --example play_export -- music.otex ["Bank name" "Cue name"]
```

## Embedding the editor

Another `egui` app (for example, a game engine editor) can embed the editor
panels via `opentone_ui` without pulling in `eframe`, `rfd`, or OS windowing
crates:

```rust
let mut audio_editor = opentone_ui::AudioEditor::with_config(
    engine.sample_rate,
    opentone_ui::EmbedConfig {
        asset_root: Some(project_root.join("assets")),
        ..Default::default()
    },
);

// Each frame:
audio_editor.tick(&mut engine, ctx);
if audio_pane_focused {
    audio_editor.handle_shortcuts(&mut engine, &host_dialogs, ctx);
}
// Draw whichever panes fit your dock/tab layout:
// audio_editor.show_timeline(&mut engine, ui);
// audio_editor.show_banks(&mut engine, &host_dialogs, ui);
// audio_editor.show_assets(&mut engine, &host_dialogs, ui);
// audio_editor.show_inspector(&mut engine, ui);
// audio_editor.show_status(&mut engine, &host_dialogs, ui);
audio_editor.show_overlays(&mut engine, &host_dialogs, ctx);
```

For host-managed saving and loading, use `snapshot_project()` (rebases paths
under `asset_root` to relative paths), `load_project()` /
`start_load_project()`, `mark_saved()`, and `export_runtime(&out_path)`.
Non-`egui` hosts can drive `opentone_core::host::EditorHost` directly.

## Workspace layout

```text
runtime/      opentone_runtime  audio engine, decoder, mixer, export loader, live link
file_format/  opentone_format   .rgxproj project format and .otex runtime export
daw_core/     opentone_core     editor state, edit handlers, undo rules, EditorHost (no UI)
daw_ui/       opentone_ui       embeddable egui panels and AudioEditor (no eframe/rfd/winit)
daw_app/      opentone_app      standalone desktop app (daw binary, eframe, native dialogs)
xtask/        xtask             local CI and formatting tasks
```

`cargo xtask ci` enforces the layering between the editor crates: `opentone_core`
cannot depend on `egui` or desktop crates, `opentone_ui` cannot depend on
`eframe`/`rfd`/windowing crates, and `opentone_ui` panels cannot construct
`EngineMessage` directly, call `continue_undo_step`, open OS dialogs, or send
`ViewportCommand`s.

## Development

```sh
cargo xtask ci    # layer checks, rustfmt, clippy (-D warnings), build, tests
cargo xtask fix   # apply rustfmt and clippy auto-fixes
```

Install the pre-push hook to run `cargo xtask ci` before pushing:

```sh
git config core.hooksPath .githooks
```

Skip once with `git push --no-verify`. The GitHub Actions workflow runs the
same command via manual dispatch.

Known issues and missing features are in [ISSUES.md](ISSUES.md).

## License

MIT OR Apache-2.0.
