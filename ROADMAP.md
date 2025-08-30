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
