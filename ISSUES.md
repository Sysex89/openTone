# Open issues

Known problems and missing pieces, roughly by priority within each group. Remove an entry
when it is fixed; add new ones as they are found.

## Needs the repository owner

1. **Archive `Sysex89/regxis_runtime`.** The runtime now lives in `runtime/`; the old
   repository has a sunset notice on `main` but is not archived yet
   (Settings → Danger Zone → Archive this repository).
2. **Delete leftover branches.** Everything in them is merged or preserved elsewhere:
   - `regxis_runtime`: `ccr-9cb05116-pcsg7p`, `detached`, `newbr`, `sunset-notice`
   - openTone: `ccr-9cb05116-pcsg7p` (merged), `newbrot` (covered by `runtime-v2-sketch`)
3. **Run the DAW by hand.** The engine, project load/save, drag and drop, cue selection
   and the track strip were tested headless only; nobody has clicked through the GUI with
   the current code.
4. **Choose a license.** There is no LICENSE file.

## Bugs and limits

5. **The audio thread still allocates.** Disk IO is off the audio thread, but edits
   (`EngineMessage` handling), `SessionInfo` snapshots and the per-block meter maps
   (`UIEvent::VolumeUpdate`) allocate inside the callback. The intended fix is a control
   thread that builds immutable snapshots for the audio thread to play; the
   `runtime-v2-sketch` branch has an early prototype of that design. It predates the
   formatting and dead-code cleanup, so port ideas from it rather than merging it.
6. **Exports go nowhere.** The DAW writes `.otex` runtime exports, but nothing in the
   runtime can load them.
7. **Two conditional-rule predicates don't work.** `ExternalParamCmp` is always false
   because there is no parameter store, and `RandomChance` uses a fixed seed, so it makes
   the same choices every run.
8. **Loop wraps happen at block boundaries.** Up to one audio block past the loop end can
   play before the playhead jumps back.
9. **Large WAVs freeze the UI while loading.** Decoding happens on the UI thread
   (`AudioEngineHandle::build_clip`) instead of a background thread.
10. **Bank load/unload is cosmetic.** It flips a flag but loads and frees no memory, and
    memory budgets are placeholders.

## Missing features

11. **No UI for behavior settings.** Conditional rules, crossfade curves and clip gain
    round-trip through project files but can only be edited by hand in the JSON.
12. **Editor basics.** No undo; Save always asks for a path (no Save vs Save As); cue
    rename/duplicate and bank import/export are stubs.
13. **Duplicating an element does not copy its clips.**

## Housekeeping

14. **Dated dependencies:** rubato 0.14, ringbuf 0.3, bincode 1 (unmaintained), and
    rfd 0.14, which pulls in code a future Rust release will reject (`ashpd` 0.8).
15. **`resources/cello.wav` (1.1 MB) is unused** since the old runtime demo was removed.
16. **No hosted CI.** GitHub Actions is not available for this private repository, so CI
    runs locally with `cargo xtask ci` (see README). The GitHub workflow is manual-only.
