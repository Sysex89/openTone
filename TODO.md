# Editor UX to-do

Additions to the editor, grouped by how soon a user runs into the gap. Bugs and missing
engine features are in [ISSUES.md](ISSUES.md). Remove an entry when it is done.

Terms: a *cue* has *layers* (tracks); a layer holds *elements* (spans of the timeline with
a behavior); an element holds *clips* (placed audio).

## Next

- [ ] **File drops on Wayland without `OPENTONE_X11`.** winit 0.31 (in beta) receives
      drag and drop on Wayland, with positions on every platform; it waits on egui moving
      to winit 0.31. That would also replace `platform::pointer_in_window`, which reads the
      pointer from the system because winit 0.30 reports no drop position.

## Adaptive behaviors

- [ ] **Loop range by dragging on the ruler**, and "set loop to selection". The ends are set
      by dragging them, Alt-clicking near one on the ruler, the ruler's right-click menu,
      or the two number fields beside the loop button.

## Polish

- [ ] **Normalised waveform view.** Waveforms are drawn at the audio's true level, so quiet
      material draws small; an option to scale each clip to its own peak.
