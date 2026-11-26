# User stories

What people do with adaptive-music middleware, and how far openTone lets them do it. The
stories come from the jobs Wwise's interactive music system (the Wwise-201 course) and FMOD
Studio's timeline logic are used for, including FMOD music as built for Hades II and Celeste.
Bugs are in [ISSUES.md](ISSUES.md) and editor gaps in [TODO.md](TODO.md).

Two people use openTone:

- the **composer**, who builds the music in the editor;
- the **integrator**, the game programmer who plays an export through the runtime.

Each story says where it comes from (Wwise, FMOD or both) and where openTone stands:

- **Supported**: it can be done as the story says.
- **Partly**: some of it can be done, or it can be done another way; the note says how.
- **Missing**: it cannot be done.

Terms: a *cue* has *layers* (tracks); a layer holds *elements* (spans of the timeline with
a behavior); an element holds *clips* (placed audio).

The stories still to do come first, in the order to build them: each stage needs only the
stages before it. Supported stories follow at the end.

## Stage 1: more than one piece sounding at once

Overlapping fades, tails, bridges and stingers all need two pieces to sound together, which
the one-cue engine cannot do. Stingers can start on markers, which exist now.

1. **More than one piece at once.** As an integrator, I want an ambience bed, a music cue
   and stingers to play together, each controlled separately, so that the score has
   independent strands. *(Both)*
   **Missing.** One engine plays one cue.

2. **Overlapping fades.** As a composer, I want to set a transition's fade-out and fade-in
   lengths, curves and offsets, overlapping if I choose, so that one piece can dissolve
   into the next. *(Both)*
   **Partly.** A change of cue fades the old cue to silence at its exit point, over the
   session's fade time, and the new cue starts there. The two never overlap, and the curve
   cannot be chosen.

3. **Pickups and tails.** As a composer, I want a section's upbeat to sound before the
   point where it enters, and its reverb tail to ring on after the point where it is left
   (Wwise entry and exit cues, pre-entry and post-exit), so that changes do not chop the
   music. *(Wwise)*
   **Missing.** The old cue fades to silence at the exit point, and the new cue starts
   exactly there.

4. **Stingers in time.** As an integrator, I want to play a short musical phrase over the
   music when something happens, starting on the next marker, beat or bar, so that
   events are scored without interrupting the music. *(Both: Wwise stingers; FMOD
   event-triggered instruments)*
   **Missing.** The runtime plays one cue at a time. The editor's asset preview plays a
   sound over the cue, but games cannot use it.

5. **Stinger variations and spacing.** As a composer, I want a stinger to choose among
   variations and not to play again within a set time, so that frequent events do not
   repeat the same phrase. *(Wwise)*
   **Missing.**

6. **Bridges.** As a composer, I want a short bridge to play between two particular cues
   (Wwise transition segments; FMOD transition timelines), so that unrelated keys and
   tempi meet smoothly. *(Both)*
   **Missing.**

7. **Rules per pair.** As a composer, I want transition settings for each from-and-to pair
   of cues, with defaults for any pair, so that combat-to-explore can differ from
   explore-to-combat. *(Wwise transition matrix)*
   **Missing.** Each cue has one way to be left and one way to be entered, whatever the
   other cue.

## Stage 2: the game's side

With transitions in place, the game can hand musical decisions to the composer.

8. **Named states.** As an integrator, I want to set a named state ("explore", "combat")
   and let the composer decide which cue each state plays and how it moves there (Wwise
   states and switches; FMOD labelled parameters), so that game code never names cues.
   *(Both)*
   **Partly.** The game changes cue with `transition_to`, which waits for the cue's exit
   point, and sets numbers that rules, volume curves and jump regions read. Parameters have no
   labelled values, and nothing maps a state to a cue.

9. **What is playing.** As an integrator, I want to read the playhead and which material
   each element has chosen, so that the game can react to the music's state. *(Both)*
   **Partly.** `UIEvent::UpdatePlayhead`, the marker, loop, jump and cue events, and
   `element_activity` exist, but elements are found by ID, and the export gives no way to look
   them up by name.

10. **Ducking.** As an integrator, I want the music to dip under dialogue and recover
    afterwards (Wwise ducking; FMOD snapshots), so that speech stays clear. *(Both)*
    **Partly.** The game can set the master volume, which glides there, but nothing ducks
    by itself.

11. **Debug a running game.** As a composer, I want to connect the editor to the running
    game and see the cue, playhead, parameter values and rule choices live (Wwise
    profiler; FMOD live update), so that I can find why the music did something.
    *(Both)*
    **Partly.** In the editor, rules show whether they hold for the current parameter
    values, and elements show their live choice; the editor cannot watch a running game.

## Stage 3: refinements

Each stands alone; take them as projects ask for them.

12. **Finer control of random choice.** As a composer, I want random choices that avoid
    the last several picks, can play every clip once before repeating (shuffle), can
    weight some clips over others, and can remember their history across plays, so that
    variation feels deliberate. *(Both)*
    **Missing.** Random avoids only the clip just played, and gives every other clip an
    equal chance.

13. **Reuse without copying.** As a composer, I want to use the same section in several
    cues and edit it in one place (Wwise segments in several playlists; FMOD referenced
    events), so that a fix reaches every use. *(Both)*
    **Partly.** Elements can be copied and pasted across cues, sharing their audio, but the
    copies are edited separately.

14. **A tempo map.** As a composer of metred music, I want to give sections a tempo and
    metre, which may change partway through, so that transitions can wait for the next bar
    or beat. *(Both: Wwise tempo and time signature per segment; FMOD tempo markers)*
    **Missing.** In both tools the tempo is only a grid for transitions, and FMOD users
    set a "wrong" tempo to get the transition points they want. Markers (story 17) serve
    music in free time, and markers placed on the bars serve metred music meanwhile.

15. **Music calls back the game.** As an integrator, I want events when the music reaches
    a marker, a beat or bar, a loop wrap or the end of a cue, so that gameplay (lights,
    animation, enemy waves) can follow the music. *(Both: Wwise music callbacks; FMOD
    marker and beat callbacks)*
    **Partly.** `UIEvent::MarkerReached`, `Looped`, `Jumped`, `CueEnded` and `CueChanged`
    report each with its exact position, after the audio block it happens in. Beats and bars
    wait for a tempo map (story 14).

16. **Effects.** As a composer, I want filters, EQ and reverb on tracks, some driven by
    parameters (Celeste's underwater EQ and cave reverb), so that the music reacts to the
    space the player is in. *(Both)*
    **Missing.** Tracks have volume, pan, mute and solo.

## Supported

17. **Marked points in the music.** As a composer, I want to place named markers at the
    points where the music may change (phrase ends, downbeats I choose by ear), so that
    transitions and the game can use them without any tempo grid. *(Wwise custom cues;
    FMOD destination and transition markers)*
    **Supported.** Markers are named points on a cue's timeline, added from the ruler's
    menu or with M at the playhead, dragged along the ruler's top strip, and renamed in the
    inspector. Several may share a name.

18. **Change at the right moment.** As a composer, I want a change of cue to wait for the
    next allowed point (immediately, the next marker, the next bar or beat, the end of the
    loop, the end of the cue), so that switches land musically. *(Both: Wwise transition
    sync; FMOD quantization)*
    **Supported.** A cue leaves at once, at the next marker (of a name, if set), at the end
    of its loop or at its end, fading to silence exactly there. The next bar or beat is the
    next marker placed on one.

19. **Choose where the new music starts.** As a composer, I want a transition to enter the
    new cue at its start, at a named marker, or at the time the old cue had reached (for
    two versions of one piece), so that the music continues sensibly. *(Both: Wwise
    destination options; FMOD destination markers)*
    **Supported.** A cue is entered at its start, at a named marker, or at the position the
    cue being left had reached; a game may name the entry when it changes cue.

20. **Jumps within a piece.** As a composer, I want the playhead to jump to a marker when a
    parameter condition holds, at the next allowed point (FMOD transition markers and
    regions with quantization, as Hades II does between boss phases), so that one cue can
    hold a piece's whole form. *(FMOD)*
    **Supported.** A jump region jumps, while its parameter condition holds, at its end
    or at the next marker inside it (of a name, if set), to a marker.

21. **Loops that hold only while the game says so.** As a composer, I want several loop
    regions in one cue, each active only while a parameter has certain values (FMOD loop
    regions with conditions, e.g. Celeste's `progress`), so that a piece can wait in one
    section and move on to the next one when the player does. *(FMOD)*
    **Supported.** A jump region that lands at its own start is a loop that holds while
    its condition does; a cue may have any number of them, besides its loop range.

22. **Audition transitions.** As a composer, I want to change parameters and cues while
    the music plays in the editor, so that I hear transitions as the player will.
    *(Both)*
    **Supported.** Parameter sliders change values live. While a cue plays, "Change to
    This Cue" in another cue's menu in the bank list changes cue as a game does: the status
    bar shows the change waiting, and the editor follows to the new cue when it happens.

23. **Material chosen by game state.** As a composer, I want an element to choose its
    clip from the game's parameters (for example a calm and a tense take), so that the music
    follows the game. *(Both)*
    **Supported.** Conditional elements choose by rules on parameters, the pass number,
    chance and the playhead. When the choice changes partway through a pass it crossfades
    (20 ms unless the element sets another length, linear or equal power), or the element
    reads parameters only as each pass starts, so a change is heard at the next pass.
    It cannot wait for a marker.

24. **Intensity layers.** As a composer, I want a parameter to fade tracks in and out along
    a curve I draw (vertical layering), so that the music thickens as tension rises.
    *(Both: Wwise RTPC on track volume; FMOD volume automation, as in Celeste's
    `layer1`..`layer3`)*
    **Supported.** A track's volume follows a parameter along a curve of points, joined
    evenly in decibels, drawn in the inspector once the track is selected by its header.
    The curve's gain applies on top of the track's volume.

25. **How fast a parameter moves.** As a composer, I want to set how quickly the music
    follows a parameter change, with separate speeds up and down (FMOD seek speed), so that
    a sudden change in the game does not jolt the music. *(FMOD)*
    **Supported.** A parameter's definition sets speeds up and down, in units per second
    (0: at once). A game can still jump to a value with `set_parameter_now`.

26. **Clip trims and fades.** As a composer, I want to trim a clip's start and end within
    its file and give it fade-in and fade-out handles, so that one long file can supply
    several clips and joins do not click. *(Both)*
    **Supported.** Dragging a clip's edges trims it within its file; dragging the handles at
    its top corners sets its fades, linear or equal power. The inspector takes the same
    values in seconds.

27. **Stems in sync.** As a composer, I want to lay a piece's stems on tracks of one
    timeline that stay sample-aligned, so that they can be mixed and switched without
    drifting. *(Both)*
    **Supported.** Layers of a cue share one timeline; clips are placed in samples.

28. **Intro, then loop the body.** As a composer, I want a cue to play its intro once and
    then loop its main section, so that the music never goes back to the intro. *(Both)*
    **Supported.** Set the cue's loop range to start after the intro.

29. **A different take on each pass.** As a composer, I want each pass through a section to
    choose its material in order, in rotation or at random, so that a loop does not sound
    the same every time. *(Both: Wwise playlist containers and random/sequence step tracks;
    FMOD multi instruments)*
    **Supported.** Sequential, Round Robin and Random elements; Random never plays the same
    clip twice in a row.

30. **Rules by pass, chance and position.** As a composer, I want material that plays every
    few passes, with some probability, or only in part of a section, so that a loop gains
    occasional events. *(FMOD trigger conditions and probability)*
    **Supported.** Conditional rules on the pass number (modulo), chance and the playhead
    range.

31. **Play an export.** As an integrator, I want to load an export and play a cue by its
    bank and cue names, so that music can be wired up without the editor. *(Both)*
    **Supported.** `runtime::load_export`, `export.cue`, `replace_session`.

32. **Named parameters.** As an integrator, I want to set parameters by name, kept in the
    ranges and starting at the defaults the composer chose, so that the game and the music
    agree on what values mean. *(Both)*
    **Supported.** `set_parameter`, `ResetParameter`; definitions come with the export.

33. **Memory by level.** As an integrator, I want to load a level's music ahead of time and
    free it afterwards, and be told when it is ready, so that music fits in memory without
    gaps. *(Both)*
    **Supported.** Bank load priorities, `LoadBank`, `UnloadBank`, `UIEvent::BankLoaded`.

34. **Transport with fades.** As an integrator, I want to play, pause, resume, stop and
    seek, with fades, so that menus and cutscenes can halt the music cleanly. *(Both)*
    **Supported.** Play, Pause, Stop and Seek, with the session's fade time.
