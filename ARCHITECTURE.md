# openTone Architecture

## Overview

openTone is organized into a hierarchical audio system designed for game engine integration and real-time performance.

## Module Hierarchy

```
Session
  └── Bank
      └── Cue  
          └── Layer
              └── Element
                  └── Clip
                      └── Asset
```

## Module Structure

```
runtime/src/
├── session/              # Top-level project management
│   ├── session.rs       # Session state and bank management
│   └── project.rs       # Serialization and file I/O
├── bank/                # Collections of related cues
│   ├── bank.rs          # Bank structure and cue management
│   └── loader.rs        # Dynamic loading with memory management
├── cue/                 # Triggerable audio events
│   ├── cue.rs           # Cue playback and layer management
│   └── trigger.rs       # Trigger parameters and conditions
├── layer/               # Audio mixing layers
│   └── layer.rs         # Layer mixing, volume, and panning
├── element/             # Interactive clip containers
│   ├── element.rs       # Element structure and clip management
│   └── behaviors/       # Playback behavior implementations
│       ├── sequential.rs # Sequential/round-robin playback
│       ├── random.rs    # Random selection with weights
│       ├── conditional.rs # Game state-based selection
│       └── crossfade.rs # Smooth transitions between clips
├── clip/                # Individual audio instances
│   ├── clip.rs          # Clip playback and fading
│   └── resampler.rs     # Sample rate conversion
└── asset_manager.rs     # Shared audio data management
```

## Key Components

### Session
- **Purpose**: Complete audio project container
- **Features**: 
  - Global settings (sample rate, channels, volume)
  - Bank management
  - Project serialization
  - Memory budget tracking

### Bank
- **Purpose**: Organize related cues by category
- **Features**:
  - Dynamic loading/unloading
  - Memory management with priorities
  - Categories (UI, Music, SFX, Voice, Ambience)
  - Load priorities (Essential, OnDemand, Background, Streaming)

### Cue
- **Purpose**: Triggerable audio event
- **Features**:
  - Multi-layer composition
  - Playback control (play, pause, stop, seek)
  - Trigger parameters (volume/pitch ranges, delays)
  - Loop settings
  - Fade in/out

### Layer
- **Purpose**: Mix and organize elements
- **Features**:
  - Volume and pan controls
  - Mute/solo functionality
  - Effects chain support (future)
  - Spatial positioning

### Element
- **Purpose**: Container with interactive behaviors
- **Behaviors**:
  - **Sequential**: Plays clips in order
  - **Round Robin**: Cycles through clips
  - **Random**: Random selection with optional weights
  - **Conditional**: Selection based on game state
  - **Crossfade**: Smooth blending between clips

### Clip
- **Purpose**: Individual audio instance
- **Features**:
  - Position and timing
  - Volume and pitch adjustment
  - Fade in/out envelopes
  - Resampling for different sample rates

## Game Integration

### Typical Usage Flow

```rust
// Initialize
let session = Session::load("game_audio.otone")?;
let engine = AudioEngine::new(session);

// Load banks by scene
engine.load_bank("UI")?;        // Always loaded
engine.load_bank("Forest")?;    // Scene-specific

// Trigger cues
engine.play_cue("UI/ButtonClick")?;
engine.play_cue_with_params("Forest/BirdAmbience", params)?;

// Update game state for conditional elements
engine.set_parameter("player_health", 0.3);
engine.set_state("time_of_day", "night");

// Unload when leaving scene
engine.unload_bank("Forest")?;
```

### Memory Management

Banks use a priority system for automatic memory management:

1. **Essential**: Never unloaded (UI, core sounds)
2. **OnDemand**: Loaded per scene/level
3. **Background**: Loaded during idle time
4. **Streaming**: Loaded in chunks as needed

### Element Behaviors

Elements provide interactive audio based on game state:

```rust
// Random footsteps
Element::new(ElementType::Random)
    .add_clip("footstep_grass_1.wav")
    .add_clip("footstep_grass_2.wav")
    .add_clip("footstep_grass_3.wav")

// Conditional music layers
Element::new(ElementType::Conditional)
    .add_clip_with_condition("combat_intense.wav", 
        Condition::health_range(0.0, 0.3))
    .add_clip_with_condition("combat_normal.wav", 
        Condition::health_range(0.3, 1.0))

// Crossfading ambience
Element::new(ElementType::Crossfade)
    .add_clip("day_ambience.wav")
    .add_clip("night_ambience.wav")
    .set_crossfade_duration(5.0)
```

## Performance Considerations

### Real-Time Safety
- No allocations in audio callback
- Lock-free communication via ringbuffers
- Pre-allocated buffers for resampling
- Separate thread for message processing

### Optimization Strategies
- Shared asset data between clip instances
- Lazy loading of bank assets
- Efficient resampling with rubato
- Minimal processing for inactive elements

## Future Enhancements

### Planned Features
- DSP effects chain per layer
- 3D spatial audio
- Advanced crossfade curves
- MIDI trigger support
- Network streaming
- Procedural audio generation

### API Extensions
- Blueprint/visual scripting support
- Unity/Unreal integration
- WebAssembly compilation
- Mobile platform optimization