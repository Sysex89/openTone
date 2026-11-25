# Open issues

Known problems and missing pieces, roughly by priority within each group. Remove an entry
when it is fixed; add new ones as they are found.

## Bugs and limits

1. **Exports go nowhere.** The DAW writes `.otex` runtime exports, but nothing in the
   runtime can load them.
2. **Two conditional-rule predicates don't work.** `ExternalParamCmp` is always false
   because there is no parameter store, and `RandomChance` uses a fixed seed, so it makes
   the same choices every run.
3. **Bank load/unload is cosmetic.** It flips a flag but loads and frees no memory, and
   memory budgets are placeholders.

## Missing features

4. **No UI for behavior settings.** Conditional rules, crossfade curves and clip gain
   round-trip through project files but can only be edited by hand in the JSON.
5. **Editor basics.** No undo; Save always asks for a path (no Save vs Save As); cue
   rename/duplicate and bank import/export are stubs.

## Housekeeping

6. **Dated dependencies:** rubato 0.14, ringbuf 0.3 and bincode 1 (unmaintained).
7. **`resources/cello.wav` (1.1 MB) is unused** since the old runtime demo was removed.
