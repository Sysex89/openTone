# openTone

An adaptive-audio toolkit in Rust:

- `runtime/`: a real-time audio engine (sessions → banks → cues → layers → elements → clips)
  with interactive clip behaviors, built on cpal.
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
