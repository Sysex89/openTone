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
4. **Importing several banks at once loses what joins them.** Import adds a file's banks
   one at a time (`EngineMessage::AddBank`), and `add_bank` in
   `runtime/src/handle/edit.rs` keeps only what stays inside the one bank: it drops a
   rule or bridge to a cue of another bank, and renumbers link IDs bank by bank. So
   importing a project's banks together loses the rules and bridges from one imported
   bank to another, and elements linked across them come in unlinked. Adding them in one
   message, with IDs remapped across the whole import, would keep them.
5. **Renaming a state group, or a state, loses which state is set.** The handle keeps the
   state last set per group name (`states_now` in `runtime/src/handle.rs`), and
   `SetStateGroup` replaces the group without carrying that over, nor does
   `DeleteStateGroup` drop it. After a rename the editor no longer marks the state set
   ("Set (now)"), and the old entry stays under the old name.
