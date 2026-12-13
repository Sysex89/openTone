# openTone

An adaptive-audio toolkit in Rust:

- `runtime/`: a real-time audio engine (sessions → banks → cues → layers → elements → clips)
  with interactive clip behaviors, built on cpal. Plays sessions built in code, by the
  editor, or loaded from a runtime export.
- `daw_core/`: the editor without its window: its state and the handlers that make every
  edit. No egui; any host can draw it.
- `daw_ui/`: the editor's embeddable `egui` panels over `daw_core` (no `eframe`, `rfd`, or
  windowing backend).
- `daw_app/`: the standalone desktop host (`daw` binary) over `daw_ui` (`eframe` window,
  system file dialogs, platform workarounds).
- `file_format/`: the editable project format (`.rgxproj`) and the runtime export (`.otex`).

## Building

Requires stable Rust (edition 2024). On Linux, install the ALSA headers first:

```sh
sudo apt-get install libasound2-dev pkg-config
```

Then:

```sh
cargo run --bin daw            # run the editor (add --release for audio performance)
cargo test --workspace         # run the tests
```

The editor also runs without an audio device; playback is then silent.

WAV files and folders can be dropped onto the editor's window from a file manager: onto a
track, they are placed there (inside an element as its clips, elsewhere as elements one
after another); anywhere else, they are added to Assets. On a Wayland session that needs
the editor to run through XWayland, since the windowing library has no Wayland drag and
drop:

```sh
OPENTONE_X11=1 cargo run --bin daw
```

## Playing an export

"Export Runtime" in the editor writes an `.otex` file and, beside it, a `<name>_assets`
directory with the audio it uses; keep the two together. The runtime loads it with
`runtime::load_export`:

```rust
let mut engine = runtime::start_audio_engine();
let export = runtime::load_export("music.otex".as_ref(), &engine.loader())?;
let cue = export.cue("Level 1", "Theme").or(export.first_cue);
engine.replace_session(export.session, cue);
engine.send(runtime::EngineMessage::Play);
engine.set_parameter("tension", 0.8); // read by rules, volume curves and effects
```

Parameters the editor defines come with the export: until the game sets one it reads its
default, and values set are kept in its range. A definition may give a parameter speeds up
and down: the music then glides to a value set at that many units a second, instead of
jumping there. `set_parameter_now` jumps whatever the speed (on loading a level, say, where
the music should not sweep through the values in between).

Parameters move the music in two ways:

- **Conditional elements** choose their clips by rules on parameters. When the choice
  changes partway through a pass, the element crossfades to the new clip (20 ms unless the
  composer sets another length); or, set to hear changes at the next pass, it reads the
  parameters only as each pass starts.
- **Tracks** can have their volume follow a parameter along a curve (layers that fade in as
  intensity rises), on top of the track's own volume.
- **Track effects** (low-pass and high-pass filters, a three-band EQ, a delay, a reverb)
  can have any setting follow a parameter: an underwater low-pass, a cave's reverb.

Random elements can shuffle, avoid the last few clips, weight clips and remember their
choices across plays, as the composer sets them.

To change cue as the composer set it up, call `engine.transition_to(bank_id, cue_id)` (IDs
from `export.cue`). The playing cue carries on to its exit point (at once, at its next
marker or next marker of a name, on its next beat or bar, at the end of its loop, or at its
end); it may ring on
past it for a tail, fading out as it ends. The new cue enters at its entry (its start, a
marker, or where the old cue had got to), fading in, and may start early for a pickup so
that its entry lands on the exit point. A rule the composer set for the pair of cues may
change any of this, or lead through a bridge cue on the way. With nothing playing, the cue
starts at its entry at once.

Several pieces can sound at once, each a voice: the music is `runtime::MAIN_VOICE`.
`engine.play_alongside(bank_id, cue_id)` starts a cue beside it (an ambience bed) and
returns its voice, for `transition_voice` and `stop_voice`. `engine.play_stinger(bank_id,
cue_id)` plays a cue once over the music, at once, at the music's next marker or on its
next beat or bar, as the cue's stinger settings say; one asked for too soon after the last of the same cue is
refused (`UIEvent::VoiceEnded` reports it). Up to 16 voices sound at once.

Within a cue, jump regions move the playhead while a parameter condition holds: when it
reaches the region's end, the next marker inside it or its next beat or bar, it jumps to
the region's start (a
loop that lets go when the condition does) or to a marker.

A game can name situations instead of cues. The composer sets up state groups ("Music":
explore, combat), each state naming a cue for the music or for a named bed;
`engine.set_state("Music", "combat")` changes that voice as the cues' settings say.
Parameters may have labelled values, set with `engine.set_parameter_label("tension",
"calm")`.

`engine.duck()` dips the music and beds (not stingers) under dialogue, by the session's
depth and attack; `engine.unduck()` brings them back over its release. Calls nest, so
overlapping lines each duck and unduck.

`engine.find_element(bank_id, cue_id, "Drums")` finds an element by name;
`engine.chosen_clips(...)` names the clips it plays now and `engine.playhead(voice)` gives a
voice's position.

`engine.enable_live_link(port)` lets the editor watch the game on the same machine: its
"Connect to Game…" shows the game's voices, parameters, states and ducking, and its
playhead and choices on the cue on show. Nothing comes back to the game. Call
`poll_events` regularly for the link to send.

`poll_events` reports where the music is, each with its voice and exact timeline position:
`UIEvent::MarkerReached` (with the marker's name), `Beat` (with its bar and beat numbers,
from the cue's tempo map: tempo markers set a tempo and metre from where they are),
`Looped`, `Jumped`, `CueEnded`, `CueChanged`, `VoiceStarted` and `VoiceEnded`. They arrive
after the audio block they happen in. The music and beds report beats; stingers do not.

The master volume and the fade time come with the export too (the fade time is how long
playback takes to fade out when it stops, pauses or switches cue, and to fade in when it
resumes partway through a cue).

Each bank has a load priority, set in the editor's bank list:

- **Essential**: its audio is read by `load_export`, before it returns.
- **Background**: read in the background straight after `replace_session`.
- **On demand**: read when the game sends `EngineMessage::LoadBank(id)`, or when one of its
  cues is selected or handed to `replace_session`. Load it ahead of time (on entering a
  level, say): a cue played before its audio has arrived is silent where the audio is
  missing. `UIEvent::BankLoaded(id)` reports when it is all there.

`EngineMessage::UnloadBank(id)` frees a bank's audio again. The editor itself loads every
bank, whatever its priority.

Exports are versioned; an export made by an older editor with a different major version is
refused, and needs exporting again.

Call `engine.poll_events()` regularly (e.g. once per frame). To try an export from the
command line:

```sh
cargo run -p runtime --release --example play_export -- music.otex ["Bank name" "Cue name"]
```

## The editor's code

The editor is three crates. `daw_core` is the editor without its window: `handlers/` makes
the edits, builds every engine message and holds the rules behind them (clamps, defaults,
conversions, names); `state.rs` and `utils/` hold the editor's state and its geometry in the
editor's own types. What lies outside the editor (file dialogs, for now) it asks of its host
through a trait (`dialogs::FileDialogs`). `daw_ui` draws the embeddable `egui` panels in `ui/`
(each with a `show_contents` widget for docks/tabs as well as a standalone `egui::Panel`
wrapper) and reports what the user changed, without depending on `eframe`, `rfd` or OS
windowing. `daw_app` (`main.rs`, `app.rs`, `platform.rs`, `dialogs.rs`) is the standalone
desktop host. So a game's own editor can host `daw_core` with its own panels, or embed
`daw_ui`'s panes directly in its own `egui` host.

The compiler keeps egui out of `daw_core` and desktop-host crates out of `daw_ui`;
`cargo xtask ci` checks first that `daw_core`'s manifest names no UI crate (`egui`, `eframe`,
`winit`, `rfd` and the like), that `daw_ui`'s manifest names no desktop-host crate (`eframe`,
`winit`, `rfd`, `image`, platform crates), and that nothing in `daw_ui`'s `ui/` builds an
`EngineMessage`, calls `continue_undo_step`, opens system dialogs directly, or sends
`ViewportCommand`s. The editor's state holds no UI types: `ui/theme.rs` derives a palette
from the host's `egui::Visuals` by default (with per-context overrides via `theme::set`,
which `daw_app` uses for its Windows 95 palette), and `ui/geometry.rs` converts between
egui's geometry and the state's.

Rules in `handlers/` are tested without a window, in `daw_core/tests/handlers.rs` and beside
the code; `daw_ui/tests/ui.rs` drives the panels through egui_kittest and checks that their
controls reach those rules.

### Embedding the editor

Another `egui` application (such as a game engine's editor) can depend on `daw_ui`, `runtime`,
and `file_format` without pulling in `eframe`, `rfd`, or OS windowing crates:

```rust
let mut audio_editor = daw_ui::AudioEditor::with_config(
    engine.sample_rate,
    daw_ui::EmbedConfig {
        asset_root: Some(project_root.join("assets")),
        ..Default::default()
    },
);

// Each frame:
audio_editor.tick(&mut engine, ctx);
if audio_pane_focused {
    audio_editor.handle_shortcuts(&mut engine, &host_dialogs, ctx);
}
// Draw whichever panes fit the host's dock/tab layout:
// audio_editor.show_timeline(&mut engine, ui);
// audio_editor.show_banks(&mut engine, &host_dialogs, ui);
// audio_editor.show_assets(&mut engine, &host_dialogs, ui);
// audio_editor.show_inspector(&mut engine, ui);
// audio_editor.show_status(&mut engine, &host_dialogs, ui);
audio_editor.show_overlays(&mut engine, &host_dialogs, ctx);
```

Host-managed persistence uses `snapshot_project()` (rebasing assets inside `asset_root` to
portable relative paths), `load_project()` / `start_load_project()`, `mark_saved()`, and
`export_runtime(&out_path)`.

## Checks (CI)

CI runs locally:

```sh
cargo xtask ci    # layer rules (above), format check, clippy (warnings are errors), build, tests
cargo xtask fix   # apply rustfmt and clippy's automatic fixes
```

To run the checks automatically before every push:

```sh
git config core.hooksPath .githooks
```

(Skip once with `git push --no-verify`.) The GitHub workflow runs the same command, but
only when started manually from the Actions tab.

## Status

Known issues and missing features are listed in [ISSUES.md](ISSUES.md).
