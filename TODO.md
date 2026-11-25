# Editor UX to-do

Additions to the editor, grouped by how soon a user runs into the gap. Bugs and missing
engine features are in [ISSUES.md](ISSUES.md). Remove an entry when it is done.

Terms: a *cue* has *layers* (tracks); a layer holds *elements* (spans of the timeline with
a behavior); an element holds *clips* (placed audio).

## First

- [ ] **Keyboard transport and delete.** Space for play/pause, Home or Enter for return to
      start, Delete/Backspace for the selected clip or element, Ctrl+D to duplicate. The
      only shortcuts today are save and undo/redo.
- [ ] **Protect unsaved work.** A modified marker in the title or status bar, and a "save
      changes?" prompt on New Project, Load Project and closing the window. All three
      currently discard the session without asking.
- [ ] **Audition assets.** A play button per asset in the asset list, so a file can be
      heard before it is placed. Needs a second playback path in the engine.
- [ ] **Track management.** Delete, rename and reorder layers. Only "Add Track" exists and
      layers keep the name "Layer N".
- [ ] **Rename elements.** An editable name field in the inspector. Names come from the
      dropped file or "Element N" and cannot be changed.
- [ ] **Timeline navigation.** Horizontal scroll (Shift+wheel, two-finger), zoom-to-fit,
      and follow-playhead during playback. The wheel only zooms and panning needs a
      middle-button drag.
- [ ] **A dragged clip stretches its element.** Dragging a clip moves it inside its
      element as now. Once the clip is pulled past the element's edge by more than a
      "magnet" distance, that edge of the element extends to keep the clip inside. Below
      that distance the clip stops at the edge. The element's other clips stay where they
      are on the timeline (extending the left edge means shifting their offsets to
      compensate). The whole drag is one undo step. Undecided: extending versus moving the
      whole element; extending is the current preference.

## Next

- [ ] **Waveforms in clips.** Clips are drawn as filled rectangles with a name.
- [ ] **"Add Empty Element" at the click position**, snapped. It is placed at time 0.
- [ ] **Relink missing audio.** Keep clips whose file is missing as placeholders and offer
      "locate file…". They are dropped on load, with only a count in the status bar.
- [ ] **Drop files from the file manager** into the asset list or straight onto a track.
      Import goes through a dialog only.
- [ ] **Remove assets from the list**, and mark the ones no clip uses.
- [ ] **Copy and paste elements across cues.** Duplicate works within a cue only.
- [ ] **Track headers beside the lanes**, holding mute/solo/volume/pan and the track name.
      The mix controls sit in a separate "Tracks" section above the timeline.
- [ ] **Recent projects**, and reopening the last project at startup.

## Adaptive behaviors

- [ ] **Show what a behavior chose.** Highlight the clip an element is playing on this
      pass and show its pass count.
- [ ] **Step through passes.** A "next pass" button to audition Sequential, Round Robin
      and Random choices without waiting for the loop to wrap.
- [ ] **Rule feedback in the inspector.** Mark the conditional rules that currently hold
      for the test parameter values.
- [ ] **Parameter sliders with a range.** Test values are bare number fields. Depends on
      parameters getting a definition (ISSUES.md, "Engine parameters have no definition").
- [ ] **Loop range by dragging on the ruler**, and "set loop to selection". The range is
      set by Alt-clicking near an end or through two number fields.

## Polish

- [ ] Element start and duration as editable numbers in the inspector.
- [ ] Clip gain by dragging on the clip.
- [ ] Status messages that expire; the last one stays until replaced.
- [ ] A shortcut overlay (`?`).
