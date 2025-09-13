# openTone Development Roadmap

This document outlines potential future directions and feature enhancements for the openTone DAW project. The ideas are inspired by best practices and analysis of advanced audio engine design.

## Architecture Evolution

The next phase of openTone development focuses on a unified architecture that supports advanced audio capabilities through coordinated improvements to both the core engine and layer system.

### Core Engine Enhancements

These foundational improvements enable the advanced layer types and provide the infrastructure for complex audio processing:

-   **Integrate a DSP Graph Library:**
    -   **Concept:** Replace manual mixing loops with a library like `fundsp` for declarative audio processing chains (e.g., `sound source -> filter -> panner -> mixer`).
    -   **Enables:** O-Layer synthesis chains, A-Layer effects processing, and modular audio routing across all layer types.
    -   **Benefit:** Simplifies implementation of synthesizers, audio effects, and complex routing while providing a unified processing model.

-   **Enforce Real-Time Safety:**
    -   **Concept:** Integrate tools like `assert_no_alloc` to guarantee no memory allocation on the audio thread.
    -   **Critical For:** O-Layer real-time synthesis where allocations would cause glitches in procedural audio generation.
    -   **Benefit:** Eliminates audio artifacts across all layer types, enabling professional-grade stability for runtime synthesis.

-   **Dedicated Event-Processing Thread:**
    -   **Concept:** Separate `EngineMessage` processing from the audio generation callback into its own thread.
    -   **Essential For:** D-Layer event handling (MIDI, OSC, automation) without disrupting real-time audio processing.
    -   **Benefit:** Keeps audio callback lean while enabling complex event processing and cross-layer coordination.

### Advanced Layer Types

Building on the core engine improvements, openTone will support multiple specialized layer types that leverage the unified processing infrastructure:

#### A-Layer (Audio Layer)
- **Purpose**: Standard audio playback (current implementation)
- **Core Dependencies**: DSP graph for effects processing, real-time safety for glitch-free playback
- **Features**:
  - Pre-recorded audio clips with resampling
  - Traditional DAW-style audio playback
  - Sample-accurate timing
  - Volume, pan, and fade automation
  - Effects chains via DSP graph integration
  
#### D-Layer (Data Layer)
- **Purpose**: Event-based and control data
- **Core Dependencies**: Dedicated event-processing thread for handling complex events without audio dropouts
- **Features**:
  - MIDI event sequences
  - OSC (Open Sound Control) messages
  - Custom event scripting
  - Parameter automation curves
  - Tempo maps and synchronization markers
  - Trigger commands for other layers
  - Cross-layer parameter modulation
- **Use Cases**:
  - Musical notation and performance data
  - Game event triggers
  - Parameter modulation over time
  - Synchronized lighting/visual control
  
#### O-Layer (Object Layer)
- **Purpose**: Runtime synthesis and procedural audio
- **Core Dependencies**: All three core improvements - DSP graph for synthesis chains, real-time safety for glitch-free generation, event thread for parameter control
- **Features**:
  - Real-time sound synthesis
  - Dynamic DSP processing chains via graph library
  - Parametric sound objects
  - Physics-based audio simulation
  - Granular synthesis
  - Spectral processing
  - O-Set integration for advanced capabilities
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

### Unified Architecture Benefits

1. **Coordinated Infrastructure**: Core improvements enable all layer types through shared systems
2. **Flexibility**: Mix traditional audio (A-Layer) with procedural synthesis (O-Layer) and event data (D-Layer)
3. **Efficiency**: Shared DSP graph processing, dedicated event handling, and real-time safety across all layers
4. **Scalability**: Modular O-Sets extend capabilities without core architecture changes
5. **Performance**: Event thread isolation and real-time guarantees ensure stable audio across all layer types
6. **Game Integration**: Perfect for dynamic game audio with coordinated audio, data, and synthesis layers
7. **Future-Proof**: Extensible architecture supports new audio technologies through O-Sets and layer evolution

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
