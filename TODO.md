# Editor UX to-do

Additions to the editor, grouped by how soon a user runs into the gap. Bugs and missing
engine features are in [ISSUES.md](ISSUES.md). Remove an entry when it is done.

Terms: a *cue* has *layers* (tracks); a layer holds *elements* (spans of the timeline with
a behavior); an element holds *clips* (placed audio).

## Next

- [ ] **Drop files from the file manager straight onto a track.** Files dropped on the
      window go into Assets; placing them on a track needs the drop position, which the
      windowing library (winit 0.30) does not report on any platform.
- [ ] **Remove assets from the list**, and mark the ones no clip uses.
- [ ] **Copy and paste elements across cues.** Duplicate works within a cue only.
- [ ] **Track headers beside the lanes**, holding mute/solo/volume/pan and the track name.
      The mix controls sit in a separate "Tracks" section above the timeline.
- [ ] **Recent projects**, and reopening the last project at startup.

## Adaptive behaviors

- [ ] **Rule feedback in the inspector.** Mark the conditional rules that currently hold
      for the test parameter values.
- [ ] **Parameter sliders with a range.** Test values are bare number fields. Depends on
      parameters getting a definition (ISSUES.md, "Engine parameters have no definition").
- [ ] **Loop range by dragging on the ruler**, and "set loop to selection". The ends are set
      by dragging them, Alt-clicking near one on the ruler, the ruler's right-click menu,
      or the two number fields beside the loop button.

## Polish

- [ ] **Open the window at a useful size.** It opens at eframe's default 800×600, which
      leaves the timeline about 60 px wide between the side panels.
- [ ] **Duplicate places the copy after the original.** Ctrl+D and "Duplicate Element" put
      the copy exactly on top of it (the engine's `DuplicateElementInCue` keeps the start).
- [ ] **Normalised waveform view.** Waveforms are drawn at the audio's true level, so quiet
      material draws small; an option to scale each clip to its own peak.
