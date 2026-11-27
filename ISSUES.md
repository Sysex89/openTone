# Open issues

Known problems and missing pieces, roughly by priority within each group. Remove an entry
when it is fixed; add new ones as they are found.

## Bugs

1. **A bed changing cue goes on to its target after that cue is deleted.** The handle
   tracks only the music's changes of cue under way (`pending_cue`, `main_changes` in
   `runtime/src/handle.rs`); `forget_cues` in `runtime/src/handle/edit.rs` cannot call off
   a bed's `Transition` already sent, so the audio thread plays the deleted cue on that
   voice and the handle lists the voice under a cue that no longer exists.
