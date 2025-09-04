# DAW Refactoring Plan for Maintainability

## Current Issues (579-line main.rs)

### 1. **Monolithic Structure**
- All code in a single file
- Mixed UI, business logic, and state management
- Difficult to navigate and maintain
- No clear separation of concerns

### 2. **Complex State Management**
- Large `DawApp` struct with many fields
- State scattered throughout the implementation
- No clear ownership of different state aspects

### 3. **Tightly Coupled Code**
- UI rendering directly mixed with event handling
- Hard to test individual components
- Difficult to modify one aspect without affecting others

## Proposed Refactored Structure

```
daw/src/
├── main.rs                    # Entry point (10 lines)
├── lib.rs                     # Module exports and re-exports
├── app.rs                     # Main application logic
├── config.rs                  # Configuration and constants
├── state.rs                   # State management structures
├── ui/
│   ├── mod.rs
│   ├── timeline.rs           # Main timeline widget
│   ├── asset_browser.rs      # Asset browser panel
│   ├── status_panel.rs       # Status bar
│   ├── transport_controls.rs # Play/pause/stop controls
│   └── context_menu.rs       # Right-click menus
├── handlers/
│   ├── mod.rs
│   ├── engine_events.rs      # Audio engine event handling
│   ├── selection.rs          # Selection state management
│   └── drag_drop.rs          # Drag and drop operations
└── utils/
    ├── mod.rs
    ├── time_format.rs        # Time formatting utilities
    ├── colors.rs             # Color generation utilities
    └── coordinates.rs        # Coordinate conversion utilities
```

## Key Benefits

### 1. **Separation of Concerns**
- **State**: Isolated in `state.rs` with clear data structures
- **UI Components**: Each panel is a separate module
- **Business Logic**: Event handlers separated from UI code
- **Configuration**: Centralized constants and themes

### 2. **Improved Maintainability**
- Small, focused modules (50-200 lines each)
- Clear interfaces between components
- Easy to locate and modify specific functionality
- Reduced cognitive load when working on features

### 3. **Better Testability**
- Individual components can be unit tested
- State management separated from UI rendering
- Business logic isolated from presentation

### 4. **Enhanced Modularity**
- Components can be reused across different contexts
- Easy to swap out implementations
- Clear dependency relationships

### 5. **Scalability**
- New features can be added as separate modules
- Existing code doesn't need to be modified for extensions
- Clear patterns for future development

## State Management Improvements

### Before (DawApp struct):
```rust
struct DawApp {
    engine_handle: AudioEngineHandle,
    imported_assets: Vec<String>,
    tracks: Vec<LayerInfo>,
    playhead_position: u64,
    sample_rate: u32,
    zoom: f32,
    view_offset_samples: i64,
    selected_clip_id: Option<u64>,
    selected_element_id: Option<u64>,
    selected_asset_id: Option<String>,
    dragging_clip: Option<(u64, egui::Vec2)>,
    clip_volumes: HashMap<u64, f32>,
    context_menu_pos: Option<(egui::Pos2, usize)>,
}
```

### After (Organized state structures):
```rust
struct DawState {
    tracks: Vec<LayerInfo>,
    imported_assets: Vec<String>,
    playhead_position: u64,
    sample_rate: u32,
    viewport: ViewportState,      // zoom, pan
    selection: SelectionState,    // selected items
    interaction: InteractionState, // drag, context menu
    clip_volumes: HashMap<u64, f32>,
    config: DawConfig,
    theme: Theme,
}
```

## UI Component Architecture

Each UI component follows a consistent pattern:

```rust
pub struct ComponentName;

impl ComponentName {
    pub fn show(state: &mut DawState, ctx: &egui::Context) {
        // Component-specific rendering logic
    }
    
    fn helper_method() {
        // Private implementation details
    }
}
```

## Configuration Management

Centralized configuration makes the codebase much more maintainable:

```rust
pub struct DawConfig {
    pub track_height: f32,
    pub ruler_height: f32,
    pub default_zoom: f32,
    // ... other constants
}

pub struct Theme {
    pub track_bg_primary: egui::Color32,
    pub clip_bg_selected: egui::Color32,
    // ... other colors
}
```

## Migration Strategy

1. **Phase 1**: Create new module structure alongside existing code
2. **Phase 2**: Move utilities and configuration
3. **Phase 3**: Extract state management
4. **Phase 4**: Refactor UI components one by one
5. **Phase 5**: Replace main.rs with refactored version
6. **Phase 6**: Remove old monolithic code

## File Size Comparison

| File | Before | After |
|------|---------|-------|
| main.rs | 579 lines | 10 lines |
| Total | 579 lines | ~1200 lines (distributed across 15 files) |
| Average per file | 579 | 80 |

While the total code increases slightly due to better organization and documentation, each individual file is much more manageable.

## Testing Strategy

With the refactored structure, we can now add comprehensive tests:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    
    #[test]
    fn test_selection_state() {
        let mut state = DawState::new(48000);
        state.select_clip(123);
        assert_eq!(state.selection.selected_clip_id, Some(123));
        assert_eq!(state.selection.selected_element_id, None);
    }
    
    #[test]
    fn test_time_formatting() {
        assert_eq!(format_time(48000, 48000), "00:01.00");
    }
    
    #[test]
    fn test_coordinate_conversion() {
        let samples = pixels_to_samples(100.0, 100.0, 48000);
        assert_eq!(samples, 48000);
    }
}
```

## Future Enhancements Enabled

This refactored structure enables several future improvements:

1. **Plugin System**: UI components could be loaded dynamically
2. **Themes**: Easy to swap different visual themes
3. **Keyboard Shortcuts**: Centralized command handling
4. **Undo/Redo**: State management can track changes
5. **Multi-window Support**: Components can be displayed in separate windows
6. **Performance Optimization**: Individual components can be optimized separately

## Conclusion

The refactored structure transforms a monolithic 579-line file into a well-organized, maintainable codebase with clear separation of concerns. Each component has a single responsibility, making the code easier to understand, test, and extend.