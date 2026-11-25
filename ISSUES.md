# Open issues

Known problems and missing pieces, roughly by priority within each group. Remove an entry
when it is fixed; add new ones as they are found.

## Needs the repository owner

1. **Delete leftover branches.** Everything in them is merged or preserved elsewhere:
   - `regxis_runtime` (archived, so unarchive it first): `ccr-9cb05116-pcsg7p`, `detached`,
     `newbr`, `sunset-notice`
   - openTone: `ccr-9cb05116-pcsg7p` (merged), and `newbrot` and `runtime-v2-sketch`
     (early sketches of the snapshot engine, superseded by `runtime/src/graph.rs`)
2. **Run the DAW by hand on the new engine.** Playback now runs from render graphs, clips
   and projects load in the background, and duplicates copy their clips. All of it is tested
   headless; nobody has listened to it or clicked through those paths in the GUI yet.
3. **Choose a license.** There is no LICENSE file.

## Bugs and limits

4. **Exports go nowhere.** The DAW writes `.otex` runtime exports, but nothing in the
   runtime can load them.
5. **Two conditional-rule predicates don't work.** `ExternalParamCmp` is always false
   because there is no parameter store, and `RandomChance` uses a fixed seed, so it makes
   the same choices every run.
6. **Bank load/unload is cosmetic.** It flips a flag but loads and frees no memory, and
   memory budgets are placeholders.

## Missing features

7. **No UI for behavior settings.** Conditional rules, crossfade curves and clip gain
   round-trip through project files but can only be edited by hand in the JSON.
8. **Editor basics.** No undo; Save always asks for a path (no Save vs Save As); cue
   rename/duplicate and bank import/export are stubs.

## Housekeeping

9. **Dated dependencies:** rubato 0.14, ringbuf 0.3 and bincode 1 (unmaintained).
10. **`resources/cello.wav` (1.1 MB) is unused** since the old runtime demo was removed.
