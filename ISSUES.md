# Open issues

Known problems and missing pieces, roughly by priority within each group. Remove an entry
when it is fixed; add new ones as they are found.

## Bugs

1. **A bed changing cue goes on to its target after that cue is deleted.** The handle
   tracks only the music's changes of cue under way (`pending_cue`, `main_changes` in
   `runtime/src/handle.rs`); `forget_cues` in `runtime/src/handle/edit.rs` cannot call off
   a bed's `Transition` already sent, so the audio thread plays the deleted cue on that
   voice and the handle lists the voice under a cue that no longer exists.
2. **Moves of two different elements within a second undo as one step.** Undo joins edits
   with the same key that follow within `UNDO_COALESCE`, and `undo_scope` in
   `runtime/src/handle.rs` keys every `MoveElementInCue` by its cue alone
   (`UndoKey::MoveElement(bank_id, cue_id)`). Drag one element, then another (or change a
   second element's Start in the inspector) within a second, and one undo puts both back.
   The other per-thing keys (`Behavior`, `ClipTrim`) carry their element or clip. The
   time rule also joins separate actions on one thing, not only the steps of a drag:
   Define on a parameter, an edit to its range and Remove definition, each within a
   second of the last, undo together, back to before Define.
3. **Names a game looks things up by can repeat.** `LoadedExport::cue` and `set_state` find
   banks, cues and states by name, and the first match wins, but nothing keeps the names
   apart: Duplicate Cue names every copy "<name> Copy" (`duplicate_cue` in
   `runtime/src/handle/edit.rs`), and renaming a bank, cue, state group or state accepts a
   name already taken. The editor's own new names ("Bank n", "Cue n", "Group n",
   "State n") skip those taken (`handlers::banks::free_name`).
