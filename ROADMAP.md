# openTone Development Roadmap

This document outlines potential future directions and feature enhancements for the openTone DAW project. The ideas are inspired by best practices and analysis of advanced audio engine design.

## Core Engine Enhancements

These are foundational improvements to the audio engine's architecture for greater stability and capability.

-   **Integrate a DSP Graph Library:**
    -   **Concept:** Instead of manual mixing loops, adopt a library like `fundsp`. This would allow us to build complex audio processing chains (e.g., `sound source -> filter -> panner -> mixer`) in a declarative and modular way.
    -   **Benefit:** Radically simplifies the implementation of synthesizers, audio effects, and complex routing.

-   **Enforce Real-Time Safety:**
    -   **Concept:** Integrate a tool like the `assert_no_alloc` crate to statically guarantee that no memory allocation occurs on the audio thread during runtime.
    -   **Benefit:** Eliminates a major source of audio glitches ("pops" and "clicks"), leading to professional-grade stability.

-   **Dedicated Event-Processing Thread:**
    -   **Concept:** Isolate the processing of `EngineMessage`s into its own thread, separate from the audio generation callback.
    -   **Benefit:** Keeps the real-time audio callback as lean and fast as possible, reducing its workload to only essential audio generation.

## Layer Architecture Evolution

### Advanced Layer Types
openTone will support multiple layer types for different data and processing needs:

#### A-Layer (Audio Layer)
- **Purpose**: Standard audio playback (current implementation)
- **Features**:
  - Pre-recorded audio clips with resampling
  - Traditional DAW-style audio playback
  - Sample-accurate timing
  - Volume, pan, and fade automation
  
#### D-Layer (Data Layer)
- **Purpose**: Event-based and control data
- **Features**:
  - MIDI event sequences
  - OSC (Open Sound Control) messages
  - Custom event scripting
  - Parameter automation curves
  - Tempo maps and synchronization markers
  - Trigger commands for other layers
- **Use Cases**:
  - Musical notation and performance data
  - Game event triggers
  - Parameter modulation over time
  - Synchronized lighting/visual control
  
#### O-Layer (Object Layer)
- **Purpose**: Runtime synthesis and procedural audio
- **Features**:
  - Real-time sound synthesis
  - Dynamic DSP processing chains
  - Parametric sound objects
  - Physics-based audio simulation
  - Granular synthesis
  - Spectral processing
- **Use Cases**:
  - Procedural game audio (footsteps, weather)
  - Dynamic music generation
  - Real-time sound effects
  - Interactive soundscapes

### O-Sets (Optional Runtime Sets)

O-Sets are modular runtime capabilities that enable advanced features:

#### Core Concept
- **Modular Extensions**: Plugin-like architecture for runtime features
- **Graceful Degradation**: If O-Set unavailable, use fallback or skip
- **Version Compatibility**: Different runtime versions support different O-Sets
- **Dynamic Loading**: O-Sets can be loaded/unloaded at runtime

#### Example O-Sets

**Audio Processing**:
- `oset-granular`: Granular synthesis and time-stretching
- `oset-spectral`: FFT-based spectral processing
- `oset-convolution`: Convolution reverb and filtering

**Synthesis**:
- `oset-analog`: Analog-modeled oscillators and filters
- `oset-fm`: FM synthesis engine
- `oset-physical`: Physical modeling synthesis

**Advanced Features**:
- `oset-neural`: Neural network-based synthesis/processing
- `oset-physics`: Physics simulation for realistic sound
- `oset-spatial3d`: Advanced 3D spatial audio with HRTF

**Integration**:
- `oset-midi`: MIDI protocol support for D-Layers
- `oset-osc`: OSC protocol for network control
- `oset-script`: Scripting engine for custom behaviors

#### Implementation Strategy

```rust
// Example O-Set interface
trait OSet {
    fn identifier(&self) -> &str;
    fn version(&self) -> Version;
    fn capabilities(&self) -> Vec<Capability>;
    fn is_compatible(&self, layer: &Layer) -> bool;
}

// Fallback system
enum LayerPlayback {
    Full(Box<dyn LayerProcessor>),
    Fallback(FallbackAudio),
    Skip,
}
```

### Benefits of Multi-Layer Architecture

1. **Flexibility**: Mix traditional audio with procedural/data content
2. **Efficiency**: D-Layers use minimal memory vs audio
3. **Scalability**: Add features without breaking compatibility
4. **Innovation**: Enable cutting-edge techniques
5. **Game Integration**: Perfect for dynamic game audio
6. **Future-Proof**: Extensible for new audio technologies

## Feature Roadmap

A list of user-facing features to evolve `openTone` into a more complete DAW.

-   **Advanced Volume Controls:**
    -   Implement separate volume controls for different categories (e.g., Master, Music, SFX, Voice).
    -   Add per-track volume faders.

-   **Positional Audio & Panning:**
    -   Add panning controls for each track to position sound in the stereo field.
    -   Explore 3D positional audio for game development or immersive sound applications.

-   **Interactive Timeline:**
    -   Allow users to drag-and-drop clips to change their position in time.
    -   Implement trimming/resizing of clips.
    -   Add snapping features (snap to grid, snap to other clips).

-   **Music System Features:**
    -   Implement crossfading between two audio clips or music tracks.
    -   Add automatic fade-in and fade-out capabilities.

-   **Audio Effects (FX) Chain:**
    -   Leveraging a DSP graph, allow users to add effects like Reverb, Delay, and Filters (Low-pass, High-pass) to each track.
    -   Create a UI for adding, removing, and configuring these effects.

-   **Synthesizers:**
    -   Integrate basic sound generators (oscillators for sine, square, sawtooth waves) as playable instruments.
    -   Add ADSR (Attack, Decay, Sustain, Release) envelopes for shaping synthesized sounds.
