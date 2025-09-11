# Element Operations Test Guide

## Overview
This guide helps test the new Element operation features in openTone, which provide interactive behaviors for audio clips.

## Element Types Implemented

1. **Sequential**: Plays clips in order, advancing to the next clip each time the element loops
2. **Round Robin**: Similar to Sequential but loops back to the first clip after the last one
3. **Random**: Randomly selects a clip for each loop iteration
4. **Conditional**: Currently plays the first clip (placeholder for game state conditions)
5. **Crossfade**: Plays all clips simultaneously (for blending/layering)

## How to Test

### 1. Launch the DAW
```bash
cargo run --release --bin daw
```

### 2. Create Elements with Different Types
1. Right-click on an empty track area
2. Select "Add Empty Element" to create a new element
3. Import multiple audio clips (at least 2-3) and drop them into the element

### 3. Change Element Type
1. Right-click on an element to open the context menu
2. Hover over "Type: [Current Type]" to see the submenu
3. Select a different type (Sequential, Round Robin, Random, etc.)
4. The element will display its type in the top-right corner (SEQ, RR, RND, COND, XFADE)

### 4. Test Playback Behaviors

#### Sequential/Round Robin Test:
- Add 3 clips to an element
- Set type to Sequential
- Play and let it loop - it should play clip 1, then clip 2, then clip 3
- Each loop should advance to the next clip

#### Random Test:
- Add multiple clips to an element
- Set type to Random
- Play and observe that clips are selected randomly on each loop

#### Crossfade Test:
- Add multiple clips to an element
- Set type to Crossfade
- All clips should play simultaneously (layered)

### 5. Visual Feedback
- Selected element type is shown in the context menu
- Element type indicator appears in the top-right of each element box
- Type abbreviations: SEQ, RR, RND, COND, XFADE

## Implementation Details

### Audio Engine Changes
- Elements now track their playback state (current index, loop count)
- `get_active_clip_index()` method determines which clip plays based on type
- State resets properly on seek/stop operations

### UI Changes
- Context menu includes Element type submenu
- Timeline displays type indicator for each element
- Type can be changed at any time via right-click menu

### Message Flow
1. UI sends `SetElementType` message to engine
2. Engine updates element type and resets playback state
3. Engine sends updated cue info back to UI
4. UI updates visual display

## Known Limitations
- Conditional type currently just plays first clip (game state integration pending)
- Random selection uses simple pseudo-random (could be improved with proper RNG)
- Crossfade doesn't yet support actual crossfading curves

## Next Steps
- Add parameter controls for Conditional elements
- Implement crossfade curves and timing
- Add probability weights for Random selection
- Visual waveform display for clips within elements