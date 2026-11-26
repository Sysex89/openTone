# openTone

An adaptive-audio toolkit in Rust:

- `runtime/`: a real-time audio engine (sessions → banks → cues → layers → elements → clips)
  with interactive clip behaviors, built on cpal. Plays sessions built in code, by the
  editor, or loaded from a runtime export.
- `daw/`: an egui desktop editor that drives the engine.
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

WAV files and folders can be dropped onto the editor's window from a file manager to add
them to Assets. On a Wayland session that needs the editor to run through XWayland, since
the windowing library has no Wayland drag and drop:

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
engine.set_parameter("tension", 0.8); // read by conditional rules
```

Parameters the editor defines come with the export: until the game sets one it reads its
default, and values set are kept in its range.

Call `engine.poll_events()` regularly (e.g. once per frame). To try an export from the
command line:

```sh
cargo run -p runtime --release --example play_export -- music.otex ["Bank name" "Cue name"]
```

## Checks (CI)

CI runs locally:

```sh
cargo xtask ci    # format check, clippy (warnings are errors), build, tests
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
