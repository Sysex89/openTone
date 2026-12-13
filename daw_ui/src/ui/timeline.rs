use crate::ui::geometry::{ToCore, ToEgui};
use crate::{
    AudioEngineHandle,
    ui::inspector::MIN_CLIP_GAIN_DB,
    ui::{
        colors::*, context_menu::ContextMenu, icons::Icon, timeline_marks, timeline_navigation,
        track_headers::TrackHeaders,
    },
};
use opentone_core::{
    handlers::{
        clip_edit,
        commands::{self, LoopEnd},
        drag_drop::{self, DragDropHandler},
        selection::SelectionHandler,
    },
    state::{DawState, GainDragState, MenuTarget},
    utils::coordinates::*,
    utils::time_format::*,
};
use std::collections::HashMap;
use std::sync::Arc;

/// The snap grid's lines come no closer together than this, in pixels.
const MIN_GRID_SPACING: f32 = 4.0;

/// Decibels per pixel of vertical Alt+drag on a clip: 50 px for 10 dB.
const GAIN_DB_PER_PIXEL: f32 = 0.2;

/// Main timeline widget containing tracks, elements, and clips
pub struct Timeline;

impl Timeline {
    pub fn show(
        state: &mut DawState,
        engine_handle: &mut AudioEngineHandle,
        ui: &mut egui::Ui,
    ) -> egui::Response {
        // Get the layer count from the current cue
        let layer_count = if let Some(current_cue) = state.current_cue() {
            current_cue.layers.len()
        } else {
            0
        };

        // The ruler, then the tracks (room for one when there are none, for its message).
        let timeline_height =
            state.config.ruler_height + state.config.track_height * layer_count.max(1) as f32;

        // The track headers on the left, the lanes (from the ruler down) on the right. A
        // narrow panel keeps half its width for the lanes.
        let area = ui.available_rect_before_wrap();
        let header_width = state.config.track_header_width.min(area.width() / 2.0);
        let column = egui::Rect::from_min_size(area.min, egui::vec2(header_width, timeline_height));
        let lanes = egui::Rect::from_min_max(
            egui::pos2(column.right(), area.top()),
            egui::pos2(area.right(), area.top() + timeline_height),
        );

        // The lanes' area is allocated once, inside the drop zone, so drawing, the wheel,
        // panning and asset drops all use the same rectangle.
        let timeline_frame = egui::Frame::default().inner_margin(0.0);
        let (response, dropped_payload) = ui
            .scope_builder(egui::UiBuilder::new().max_rect(lanes), |ui| {
                // Scrolled sideways, elements, clips and the playhead lie partly left of the
                // lanes; the track headers are there.
                ui.shrink_clip_rect(lanes);
                ui.dnd_drop_zone::<Arc<String>, ()>(timeline_frame, |ui| {
                    let size = egui::Vec2::new(ui.available_width(), timeline_height);
                    let (timeline_rect, background) =
                        ui.allocate_exact_size(size, egui::Sense::hover());
                    Self::draw_timeline_content(
                        state,
                        engine_handle,
                        ui,
                        timeline_rect,
                        &background,
                    );
                })
            })
            .inner;
        TrackHeaders::show(state, engine_handle, ui, column);

        // Handle dropped assets
        if let Some(asset_id_arc) = dropped_payload
            && let Some(pos) = ui.input(|i| i.pointer.hover_pos())
        {
            DragDropHandler::handle_asset_drop(
                state,
                engine_handle,
                &asset_id_arc,
                pos.to_core(),
                response.response.rect.to_core(),
            );
        }

        response.response
    }

    fn draw_timeline_content(
        state: &mut DawState,
        engine_handle: &mut AudioEngineHandle,
        ui: &mut egui::Ui,
        timeline_rect: egui::Rect,
        inner_response: &egui::Response,
    ) {
        // Draw background
        ui.painter()
            .rect_filled(timeline_rect, 0.0, crate::ui::theme::for_ui(ui).timeline_bg);

        // Move the view: follow the playhead, then wheel/touchpad scrolling and zooming.
        state.viewport.timeline_rect = timeline_rect.to_core();
        timeline_navigation::follow_playhead(state);
        timeline_navigation::handle_scroll_and_zoom(state, ui, inner_response);
        timeline_navigation::handle_middle_drag(state, ui, inner_response);

        // The connected game's music, if it plays this cue.
        state.game_view = state
            .current_bank()
            .zip(state.current_cue())
            .map(|(bank, cue)| (bank.name.clone(), cue.name.clone()))
            .and_then(|(bank, cue)| {
                opentone_core::live_client::game_on_cue(state, &bank, &cue, state.sample_rate)
            });

        // A press on a loop end grabs it before the ruler (or anything else) takes the
        // press for its own.
        Self::handle_loop_interaction(state, engine_handle, ui, timeline_rect);

        // Draw time ruler
        Self::draw_time_ruler(state, engine_handle, ui, timeline_rect);

        // Draw cue indicator
        Self::draw_cue_indicator(state, ui, timeline_rect);

        // The tracks' backgrounds (or the message standing in for them), the snap grid and
        // the drop cue over those, then the elements and clips over all of it.
        let layers = state
            .current_cue()
            .map(|c| c.layers.clone())
            .unwrap_or_default();
        if layers.is_empty() {
            Self::draw_no_cue_message(state, ui, timeline_rect);
        } else {
            Self::draw_tracks(state, ui, &layers, timeline_rect);
        }
        Self::draw_snap_grid(state, ui, timeline_rect);
        if inner_response.dnd_hover_payload::<Arc<String>>().is_some() {
            ui.painter().rect_filled(
                timeline_rect,
                0.0,
                crate::ui::theme::for_ui(ui).dnd_hover_overlay,
            );
        }
        for (track_idx, track) in layers.iter().enumerate() {
            let track_top = track_top_y(
                track_idx,
                timeline_rect.to_core(),
                state.config.ruler_height,
                state.config.track_height,
            );
            Self::draw_elements_for_track(state, ui, track, track_top, timeline_rect);
        }
        timeline_marks::draw_marker_lines(state, ui, timeline_rect);

        // Handle drag and drop
        Self::handle_drag_and_drop(state, engine_handle, ui, timeline_rect);

        // Draw playhead
        Self::draw_playhead(state, ui, timeline_rect);
        // Draw loop range if enabled
        Self::draw_loop_region(state, ui, timeline_rect);
    }

    /// The ruler above the tracks: clicks and drags on it, the time ticks, the tempo map's
    /// bars and beats, and the markers and jump regions along its top.
    fn draw_time_ruler(
        state: &mut DawState,
        engine_handle: &mut AudioEngineHandle,
        ui: &mut egui::Ui,
        timeline_rect: egui::Rect,
    ) {
        let ruler_rect = egui::Rect::from_min_size(
            timeline_rect.min,
            egui::vec2(timeline_rect.width(), state.config.ruler_height),
        );
        Self::ruler_input(state, engine_handle, ui, timeline_rect, ruler_rect);
        Self::draw_time_ticks(state, ui, timeline_rect, ruler_rect);
        Self::draw_beats(state, ui, timeline_rect, ruler_rect);
        ui.painter().rect_stroke(
            ruler_rect,
            0.0,
            egui::Stroke::new(1.0_f32, crate::ui::theme::for_ui(ui).track_separator),
            egui::StrokeKind::Middle,
        );
        // Markers and jump regions along its top, over the ruler's own clicks.
        timeline_marks::show(state, engine_handle, ui, timeline_rect);
    }

    /// A press or drag moves the playhead, Shift+drag draws a loop, right-click opens the
    /// ruler's menu.
    fn ruler_input(
        state: &mut DawState,
        engine_handle: &mut AudioEngineHandle,
        ui: &mut egui::Ui,
        timeline_rect: egui::Rect,
        ruler_rect: egui::Rect,
    ) {
        let ruler_response = ui.interact(
            ruler_rect,
            ui.scope_id().with("ruler"),
            egui::Sense::click_and_drag(),
        );

        // Press or drag with the primary button to move the playhead; Shift+drag to draw a
        // loop range; right-click for the ruler's menu.
        // From where the button went down: a drag is only recognised once the pointer has
        // moved a little.
        if ruler_response.drag_started_by(egui::PointerButton::Primary)
            && ui.input(|i| i.modifiers.shift)
            && state.interaction.loop_drag.is_none()
            && let Some(pos) = ui.input(|i| i.pointer.press_origin())
        {
            commands::begin_loop_draw(state, time_at_x(state, timeline_rect, pos.x));
        }
        if state.interaction.loop_draw.is_some() {
            if ruler_response.dragged()
                && let Some(pos) = ruler_response.interact_pointer_pos()
            {
                let time = time_at_x(state, timeline_rect, pos.x);
                commands::draw_loop(state, engine_handle, time);
            }
            if !ruler_response.dragged() {
                state.interaction.loop_draw = None;
            }
        }
        if ruler_response.clicked_by(egui::PointerButton::Secondary)
            && let Some(pos) = ruler_response.interact_pointer_pos()
        {
            let time = time_at_x(state, timeline_rect, pos.x);
            ContextMenu::open(state, pos, MenuTarget::Ruler { time });
        }
        // Not while a loop end is dragged here, nor on Alt+click, which moves a loop end.
        if ruler_response.is_pointer_button_down_on()
            && state.interaction.loop_draw.is_none()
            && state.interaction.loop_drag.is_none()
            && !ui.input(|i| i.modifiers.shift || i.modifiers.alt)
            && ui.input(|i| i.pointer.primary_down())
            && let Some(pos) = ruler_response.hover_pos()
        {
            let x_in_widget = pos.x - timeline_rect.min.x;
            let new_playhead_samples = state.viewport.view_offset_samples
                + pixels_to_samples(x_in_widget, state.viewport.zoom, state.sample_rate);
            if new_playhead_samples >= 0 {
                commands::move_playhead(state, engine_handle, new_playhead_samples as u64);
            }
        }
    }

    /// Time along the ruler: a tick every minor step, longer and labelled at round times.
    fn draw_time_ticks(
        state: &DawState,
        ui: &egui::Ui,
        timeline_rect: egui::Rect,
        ruler_rect: egui::Rect,
    ) {
        let samples_per_second = state.sample_rate as f64;
        let view_start_seconds = state.viewport.view_offset_samples as f64 / samples_per_second;
        let view_end_seconds =
            view_start_seconds + (timeline_rect.width() as f64 / state.viewport.zoom as f64);

        let (major, minors_per_major) = ruler_ticks(state.viewport.zoom);
        let minor = major / minors_per_major as f64;
        // Every minor step in view, counted from zero so the labelled ones stay put.
        let first = (view_start_seconds / minor).ceil() as i64;
        let last = (view_end_seconds / minor).floor() as i64;
        for step in first..=last {
            let time = step as f64 * minor;
            let x = timeline_rect.min.x
                + ((time - view_start_seconds) * state.viewport.zoom as f64) as f32;
            let is_major_tick = step.rem_euclid(minors_per_major as i64) == 0;
            let tick_height = if is_major_tick { 10.0 } else { 5.0 };
            let y_start = ruler_rect.bottom() - tick_height;

            ui.painter().line_segment(
                [egui::pos2(x, y_start), egui::pos2(x, ruler_rect.bottom())],
                egui::Stroke::new(1.0_f32, crate::ui::theme::for_ui(ui).ruler_lines),
            );

            if is_major_tick {
                ui.painter().text(
                    egui::pos2(x + 3.0, y_start - 12.0),
                    egui::Align2::LEFT_TOP,
                    format_time_ruler(time),
                    egui::FontId::proportional(10.0),
                    crate::ui::theme::for_ui(ui).ruler_text,
                );
            }
        }
    }

    /// The cue's tempo map along the ruler's bottom edge: bar lines long and numbered, beats
    /// short, and beats left out where they would crowd.
    fn draw_beats(
        state: &DawState,
        ui: &egui::Ui,
        timeline_rect: egui::Rect,
        ruler_rect: egui::Rect,
    ) {
        let view_end = state.viewport.view_offset_samples.max(0) as u64
            + pixels_to_samples(
                timeline_rect.width(),
                state.viewport.zoom,
                state.sample_rate,
            )
            .max(0) as u64;
        let beats = state.current_beats(view_end);
        let samples_to_pixels = state.viewport.zoom / state.sample_rate as f32;
        // Beats closer than this many pixels are not drawn (bar lines still are).
        let beat_gap = beats
            .windows(2)
            .map(|w| (w[1].position - w[0].position) as f32 * samples_to_pixels)
            .fold(f32::INFINITY, f32::min);
        let mut last_label = f32::NEG_INFINITY;
        for beat in &beats {
            let x = timeline_rect.min.x
                + (beat.position as i64 - state.viewport.view_offset_samples) as f32
                    * samples_to_pixels;
            if x < timeline_rect.min.x - 1.0 {
                continue;
            }
            if x > timeline_rect.max.x {
                break;
            }
            let bar_line = beat.beat == 1;
            if !bar_line && beat_gap < 4.0 {
                continue;
            }
            let height = if bar_line { 8.0 } else { 3.0 };
            ui.painter().line_segment(
                [
                    egui::pos2(x, ruler_rect.bottom() - height),
                    egui::pos2(x, ruler_rect.bottom()),
                ],
                egui::Stroke::new(1.0_f32, crate::ui::theme::for_ui(ui).marker),
            );
            if bar_line && x - last_label > 24.0 {
                ui.painter().text(
                    egui::pos2(x + 2.0, ruler_rect.bottom() - 1.0),
                    egui::Align2::LEFT_BOTTOM,
                    beat.bar.to_string(),
                    egui::FontId::proportional(8.0),
                    crate::ui::theme::for_ui(ui).marker,
                );
                last_label = x;
            }
        }
    }

    /// A faint line at each snap point in view, leaving out lines that would come closer
    /// than [`MIN_GRID_SPACING`] to the last one drawn.
    fn draw_snap_grid(state: &DawState, ui: &mut egui::Ui, timeline_rect: egui::Rect) {
        if !state.snap_enabled {
            return;
        }
        let samples_to_pixels = state.viewport.zoom / state.sample_rate as f32;
        let view_start = state.viewport.view_offset_samples.max(0) as u64;
        let view_end = view_start + (timeline_rect.width() / samples_to_pixels).max(0.0) as u64 + 1;
        let snapper = state.snapper();
        let points: Box<dyn Iterator<Item = u64>> = if let Some(grid) = &snapper.beats {
            Box::new(grid.points_in(view_start, view_end).into_iter())
        } else {
            let interval = state.snap_interval_samples;
            // Even steps: if the first two would crowd, they all would.
            if interval == 0 || (interval as f32 * samples_to_pixels) < MIN_GRID_SPACING {
                return;
            }
            let first = view_start.div_ceil(interval) * interval;
            Box::new((first..view_end).step_by(interval as usize))
        };
        let grid = egui::Stroke::new(1.0_f32, egui::Color32::from_rgba_unmultiplied(0, 0, 0, 25));
        let mut last_x = f32::NEG_INFINITY;
        for p in points {
            let x = timeline_rect.min.x
                + (p as i64 - state.viewport.view_offset_samples) as f32 * samples_to_pixels;
            if x < timeline_rect.min.x || x > timeline_rect.max.x || x - last_x < MIN_GRID_SPACING {
                continue;
            }
            last_x = x;
            ui.painter().line_segment(
                [
                    egui::pos2(x, timeline_rect.min.y + state.config.ruler_height),
                    egui::pos2(x, timeline_rect.max.y),
                ],
                grid,
            );
        }
    }

    /// Each track's background, and its right-click menu.
    fn draw_tracks(
        state: &mut DawState,
        ui: &mut egui::Ui,
        layers: &[opentone_runtime::LayerInfo],
        timeline_rect: egui::Rect,
    ) {
        for (track_idx, track_data) in layers.iter().enumerate() {
            let track_top = track_top_y(
                track_idx,
                timeline_rect.to_core(),
                state.config.ruler_height,
                state.config.track_height,
            );

            let track_rect = egui::Rect::from_min_size(
                egui::pos2(timeline_rect.min.x, track_top),
                egui::vec2(timeline_rect.width(), state.config.track_height),
            );

            // Draw track background
            let bg_color = track_background_color(track_idx, &crate::ui::theme::for_ui(ui));
            ui.painter().rect_filled(track_rect, 0.0, bg_color);
            ui.painter().line_segment(
                [track_rect.left_top(), track_rect.right_top()],
                egui::Stroke::new(1.0_f32, crate::ui::theme::for_ui(ui).track_separator),
            );

            // Handle right-click on track
            let track_response = ui.interact(
                track_rect,
                ui.scope_id().with(("track", track_data.id)),
                egui::Sense::click(),
            );
            if track_response.clicked_by(egui::PointerButton::Secondary)
                && let Some(click_pos) = track_response.interact_pointer_pos()
            {
                let target = MenuTarget::Track {
                    layer_id: track_data.id,
                    time: time_at_x(state, timeline_rect, click_pos.x),
                };
                ContextMenu::open(state, click_pos, target);
            }
        }
    }

    /// A track's elements: each one's input and drawing, then its clips.
    fn draw_elements_for_track(
        state: &mut DawState,
        ui: &mut egui::Ui,
        track: &opentone_runtime::LayerInfo,
        track_top: f32,
        timeline_rect: egui::Rect,
    ) {
        for element in &track.elements {
            let element_rect: egui::Rect = calculate_element_rect(
                &state.timeline_view(timeline_rect.to_core()),
                element.start_time_samples,
                element.duration_samples,
                track_top,
                state.config.track_height,
                state.config.element_padding,
            )
            .to_egui();
            Self::element_input(state, ui, element, element_rect, timeline_rect);
            Self::paint_element(state, ui, element, element_rect);
            Self::draw_clips_for_element(state, ui, element, track_top, timeline_rect);
        }
    }

    /// An element's input: a click selects it (with Ctrl, Cmd on macOS, it joins or leaves
    /// the selection); a drag from near an edge resizes it, from elsewhere moves it and the
    /// rest of the selection; right-click opens its menu.
    fn element_input(
        state: &mut DawState,
        ui: &mut egui::Ui,
        element: &opentone_runtime::ElementInfo,
        element_rect: egui::Rect,
        timeline_rect: egui::Rect,
    ) {
        let response = ui.interact(
            element_rect,
            ui.scope_id().with(("element", element.id)),
            egui::Sense::click_and_drag(),
        );
        if response.clicked() {
            let toggle = ui.input(|i| i.modifiers.command);
            SelectionHandler::select_element_with_modifiers(state, element.id, toggle);
        }
        // Measured from where the button went down: egui reports the drag only once the
        // pointer has moved a few pixels, and the element must not lag by that much.
        if response.drag_started_by(egui::PointerButton::Primary)
            && let Some(pointer_pos) = ui
                .input(|i| i.pointer.press_origin())
                .or(response.interact_pointer_pos())
        {
            const EDGE_GRAB: f32 = 5.0;
            let edge = check_element_edge(
                &state.timeline_view(timeline_rect.to_core()),
                pointer_pos.x,
                element.start_time_samples,
                element.duration_samples,
                EDGE_GRAB,
            );
            match edge {
                Some(edge) => DragDropHandler::start_element_resize(state, element.id, edge),
                None => DragDropHandler::start_element_drag(
                    state,
                    element.id,
                    pointer_pos.to_core(),
                    element_rect.min.to_core(),
                ),
            }
        }
        if response.clicked_by(egui::PointerButton::Secondary)
            && let Some(click_pos) = response.interact_pointer_pos()
        {
            SelectionHandler::select_element_for_menu(state, element.id);
            let target = MenuTarget::Element {
                element_id: element.id,
            };
            ContextMenu::open(state, click_pos, target);
        }
    }

    /// An element as it stands: filled by whether it is selected, its name (saying if it is
    /// linked, and to how many), the pass playback is on, its type, and how many lanes its
    /// clips take.
    fn paint_element(
        state: &DawState,
        ui: &egui::Ui,
        element: &opentone_runtime::ElementInfo,
        element_rect: egui::Rect,
    ) {
        let theme = crate::ui::theme::for_ui(ui);
        let painter = ui.painter();
        let primary = state.selection.selected_element_id == Some(element.id);
        let multi = state.selection.selected_element_ids.contains(&element.id);
        let (fill, name_color) = match (primary, multi) {
            (true, _) => (theme.element_bg_selected, theme.element_text_selected),
            (false, true) => (theme.element_bg_multi, theme.element_text_selected),
            (false, false) => (theme.element_bg, theme.element_name_text),
        };
        painter.rect_filled(element_rect, 3.0, fill);
        let title = match element.link {
            Some(link) => {
                let count = state
                    .session
                    .iter()
                    .flat_map(|s| s.banks.iter())
                    .flat_map(|b| b.cue_infos.iter())
                    .flat_map(|c| c.layers.iter())
                    .flat_map(|l| l.elements.iter())
                    .filter(|e| e.link == Some(link))
                    .count();
                format!("{} (linked, {count})", element.name)
            }
            None => element.name.clone(),
        };
        let top = element_rect.min.y + 2.0;
        let small = |size| egui::FontId::proportional(size);
        let name_rect = painter.text(
            egui::pos2(element_rect.min.x + 5.0, top),
            egui::Align2::LEFT_TOP,
            title,
            small(9.0),
            name_color,
        );
        if let Some(activity) = state.element_activity.get(&element.id)
            && activity.pass > 0
        {
            painter.text(
                egui::pos2(name_rect.max.x + 6.0, top),
                egui::Align2::LEFT_TOP,
                format!("pass {}", activity.pass),
                small(9.0),
                theme.pass_text,
            );
        }
        painter.text(
            egui::pos2(element_rect.max.x - 5.0, top),
            egui::Align2::RIGHT_TOP,
            element.element_type.abbreviation(),
            small(8.0),
            theme.element_type_text,
        );
        let lanes = Self::calculate_clip_lanes(element)
            .values()
            .max()
            .copied()
            .unwrap_or(0)
            + 1;
        if lanes > 1 {
            painter.text(
                egui::pos2(element_rect.max.x - 35.0, top),
                egui::Align2::RIGHT_TOP,
                format!("{lanes} lanes"),
                small(8.0),
                theme.stack_indicator_text,
            );
        }
    }

    /// The element's clips, in lanes where they overlap: each clip's input (selection, its
    /// menu, the drags it starts) and its drawing.
    fn draw_clips_for_element(
        state: &mut DawState,
        ui: &mut egui::Ui,
        element: &opentone_runtime::ElementInfo,
        track_top: f32,
        timeline_rect: egui::Rect,
    ) {
        let lanes = ClipLanes::of(state, element);
        if lanes.count > 1 {
            Self::draw_lane_dividers(state, ui, element, track_top, timeline_rect, &lanes);
        }
        let samples_per_pixel = state.sample_rate as f32 / state.viewport.zoom;
        for (index, clip) in element.clips.iter().enumerate() {
            let lane = lanes.of_clip.get(&clip.id).copied().unwrap_or(0);
            let clip_rect: egui::Rect = calculate_clip_rect(
                &state.timeline_view(timeline_rect.to_core()),
                element.start_time_samples + clip.element_offset_samples,
                clip.length_samples,
                track_top + lane as f32 * lanes.height,
                lanes.height,
                lanes.padding,
            )
            .to_egui();
            // Skip clips not in view
            if clip_rect.max.x < timeline_rect.min.x || clip_rect.min.x > timeline_rect.max.x {
                continue;
            }
            let place = ClipPlace {
                rect: clip_rect,
                lane,
                lanes: lanes.count,
                samples_per_pixel,
                timeline: timeline_rect,
            };
            let response = Self::clip_input(state, ui, element, clip, &place);
            Self::paint_clip(state, ui, element, index, clip, &place, &response);
        }
    }

    /// Thin lines between the lanes of an element whose clips overlap.
    fn draw_lane_dividers(
        state: &DawState,
        ui: &egui::Ui,
        element: &opentone_runtime::ElementInfo,
        track_top: f32,
        timeline_rect: egui::Rect,
        lanes: &ClipLanes,
    ) {
        let element_rect: egui::Rect = calculate_element_rect(
            &state.timeline_view(timeline_rect.to_core()),
            element.start_time_samples,
            element.duration_samples,
            track_top,
            state.config.track_height,
            state.config.element_padding,
        )
        .to_egui();
        for i in 1..lanes.count {
            let y = track_top + i as f32 * lanes.height;
            ui.painter().line_segment(
                [
                    egui::pos2(element_rect.min.x, y),
                    egui::pos2(element_rect.max.x, y),
                ],
                egui::Stroke::new(0.5_f32, crate::ui::theme::for_ui(ui).lane_divider),
            );
        }
    }

    /// A clip's input: a press (not the middle button, which pans) selects it; right-click
    /// opens its menu; a drag on an edge or fade handle trims or fades it, with Alt sets its
    /// gain, and elsewhere moves it.
    fn clip_input(
        state: &mut DawState,
        ui: &mut egui::Ui,
        element: &opentone_runtime::ElementInfo,
        clip: &opentone_runtime::ClipInfo,
        place: &ClipPlace,
    ) -> egui::Response {
        let clip_rect = place.rect;
        let response = ui
            .interact(
                clip_rect,
                ui.scope_id().with(clip.id),
                egui::Sense::click_and_drag(),
            )
            .on_hover_text(
                "Drag to move · Alt+drag up or down to set the gain · drag an edge to \
                 trim · drag a handle at a top corner to fade",
            );
        let part_at = |pos: egui::Pos2| {
            clip_edit::part_at(
                clip_rect.to_core(),
                clip,
                place.samples_per_pixel,
                pos.to_core(),
            )
        };
        if response
            .hover_pos()
            .is_some_and(|pos| part_at(pos).is_some())
        {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        // Held down on it, or clicked: a quick tap presses and releases within one frame,
        // and is never seen held.
        if (response.is_pointer_button_down_on() && !ui.input(|i| i.pointer.middle_down()))
            || response.clicked_by(egui::PointerButton::Primary)
            || response.clicked_by(egui::PointerButton::Secondary)
        {
            SelectionHandler::select_clip(state, clip.id);
        }
        if response.clicked_by(egui::PointerButton::Secondary)
            && let Some(click_pos) = response.interact_pointer_pos()
        {
            ContextMenu::open(state, click_pos, MenuTarget::Clip { clip_id: clip.id });
        }
        if !response.drag_started_by(egui::PointerButton::Primary) {
            return response;
        }
        // Where the button went down: a drag is only recognised once the pointer has moved.
        let origin = ui.input(|i| i.pointer.press_origin().or(i.pointer.interact_pos()));
        if let Some(part) = origin.and_then(part_at) {
            clip_edit::begin(state, clip, element.start_time_samples, part);
        } else if ui.input(|i| i.modifiers.alt) {
            if state.interaction.loop_drag.is_none() {
                let start_db = clip.gain_db.max(MIN_CLIP_GAIN_DB);
                state.interaction.gain_drag = Some(GainDragState {
                    clip_id: clip.id,
                    start_db,
                    db: start_db,
                    sent_db: None,
                });
            }
        } else {
            DragDropHandler::start_clip_drag_with_lane(
                state,
                clip.id,
                origin.unwrap_or_default().to_core(),
                clip_rect.min.to_core(),
                place.lane,
                place.lanes,
            );
        }
        response
    }

    /// A clip as it stands: filled by selection and whether its audio is there, its
    /// waveform and fades, outlined by what playback (and a connected game) chose, the gain
    /// an Alt+drag has reached, and its name.
    fn paint_clip(
        state: &DawState,
        ui: &egui::Ui,
        element: &opentone_runtime::ElementInfo,
        index: usize,
        clip: &opentone_runtime::ClipInfo,
        place: &ClipPlace,
        response: &egui::Response,
    ) {
        let theme = crate::ui::theme::for_ui(ui);
        let clip_rect = place.rect;
        let selected = state.selection.selected_clip_id == Some(clip.id);
        // A missing file shows red; clips of an unloaded bank (no audio in memory) faded.
        let missing = commands::is_missing(state, &clip.asset_id);
        let fill_color = match (missing, clip.is_loaded, selected) {
            (true, _, _) => theme.clip_missing_bg,
            (false, true, true) => theme.clip_bg_selected,
            (false, true, false) => theme.clip_bg,
            (false, false, true) => theme.clip_bg_selected.gamma_multiply(0.4),
            (false, false, false) => theme.clip_bg.gamma_multiply(0.4),
        };
        let dragged = state
            .interaction
            .dragging_clip
            .as_ref()
            .is_some_and(|drag| drag.clip_id == clip.id);
        // The clip its element is playing (or would play here) on this pass.
        let chosen = state
            .element_activity
            .get(&element.id)
            .is_some_and(|a| index < 64 && a.clips & (1 << index) != 0);
        let (stroke_width, stroke_color) = if dragged {
            (1.0, theme.clip_dragging_stroke)
        } else if chosen {
            (2.5, theme.clip_playing_stroke)
        } else {
            (1.0, theme.clip_stroke)
        };
        ui.painter().rect_filled(clip_rect, 5.0, fill_color);
        if clip.is_loaded {
            Self::draw_waveform(state, ui, clip, clip_rect, place.timeline);
        }
        Self::draw_fades(
            ui,
            clip,
            clip_rect,
            place.samples_per_pixel,
            response.hovered() || selected,
        );
        ui.painter().rect_stroke(
            clip_rect,
            5.0,
            egui::Stroke::new(stroke_width, stroke_color),
            egui::StrokeKind::Middle,
        );
        // What the connected game's element of this name chose.
        let game_chose = state.game_view.as_ref().is_some_and(|game| {
            game.chosen
                .iter()
                .any(|(name, clips)| *name == element.name && clips.contains(&clip.name))
        });
        if game_chose {
            ui.painter().rect_stroke(
                clip_rect.shrink(3.0),
                4.0,
                egui::Stroke::new(1.5, theme.marker),
                egui::StrokeKind::Middle,
            );
        }
        if let Some(drag) = &state.interaction.gain_drag
            && drag.clip_id == clip.id
        {
            ui.painter().text(
                egui::pos2(clip_rect.max.x + 4.0, clip_rect.center().y),
                egui::Align2::LEFT_CENTER,
                format!("{:+.1} dB", drag.db),
                egui::FontId::proportional(12.0),
                theme.clip_playing_stroke,
            );
        }
        // A missing file: a warning icon before the name, and the reason after it.
        let mut name_pos = clip_rect.min + egui::vec2(5.0, 5.0);
        let name = if missing {
            let icon_rect = egui::Rect::from_min_size(name_pos, egui::vec2(12.0, 12.0));
            Icon::Warning.paint(ui, icon_rect, theme.clip_text);
            name_pos.x += 15.0;
            format!("{} (missing)", clip.name)
        } else {
            clip.name.clone()
        };
        ui.painter().text(
            name_pos,
            egui::Align2::LEFT_TOP,
            name,
            egui::FontId::proportional(12.0),
            theme.clip_text,
        );
    }

    /// The clip's fades as curves over it (gain rising from its bottom edge to its top), and
    /// with `handles`, the handles that set them.
    fn draw_fades(
        ui: &egui::Ui,
        clip: &opentone_runtime::ClipInfo,
        rect: egui::Rect,
        samples_per_pixel: f32,
        handles: bool,
    ) {
        let (fade_in, fade_out) = clip_edit::fade_handles(rect.to_core(), clip, samples_per_pixel);
        let stroke = egui::Stroke::new(1.5, crate::ui::theme::for_ui(ui).clip_playing_stroke);
        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        // `t` from 0 (silent) to 1 (full) between x positions `from` and `to`.
        let fade = |from: f32, to: f32| {
            let points = (0..=24)
                .map(|k| {
                    let t = k as f32 / 24.0;
                    let x = from + (to - from) * t;
                    egui::pos2(x, rect.bottom() - clip.fade_curve.gain(t) * rect.height())
                })
                .collect();
            egui::Shape::line(points, stroke)
        };
        if clip.fade_in_samples > 0 {
            painter.add(fade(rect.left(), fade_in));
        }
        if clip.fade_out_samples > 0 {
            painter.add(fade(rect.right(), fade_out));
        }
        if handles {
            for x in [fade_in, fade_out] {
                let handle = egui::Rect::from_center_size(
                    egui::pos2(x, rect.top() + clip_edit::HANDLE_BAND / 2.0),
                    egui::vec2(7.0, 7.0),
                );
                painter.rect_filled(
                    handle,
                    1.0,
                    crate::ui::theme::for_ui(ui).clip_playing_stroke,
                );
            }
        }
    }

    /// The clip's audio as one vertical min/max line per pixel column, scaled by its gain
    /// (or, normalised, to the peak of the part it plays), once its overview has been
    /// computed. A silenced clip draws its centre line either way.
    fn draw_waveform(
        state: &DawState,
        ui: &egui::Ui,
        clip: &opentone_runtime::ClipInfo,
        clip_rect: egui::Rect,
        timeline_rect: egui::Rect,
    ) {
        let Some(peaks) = state.waveforms.get(&clip.asset_id) else {
            return;
        };
        let area = clip_rect.shrink2(egui::vec2(1.0, 3.0));
        let visible = area.intersect(timeline_rect);
        if !visible.is_positive() {
            return;
        }
        let half_height = area.height() / 2.0;
        let center = area.center().y;
        let frames_per_pixel = state.sample_rate as f32 / state.viewport.zoom;
        // The part of the file the clip plays.
        let first = (clip.source_offset_samples as usize).min(peaks.frames());
        let end = (first + clip.length_samples as usize).min(peaks.frames());
        let gain = if clip.gain_db == f32::NEG_INFINITY {
            0.0
        } else if state.viewport.normalize_waveforms {
            let peak = peaks
                .range(first, end)
                .map_or(0.0, |(lo, hi)| lo.abs().max(hi.abs()));
            // Digital silence stays a line rather than being blown up.
            if peak > 1e-6 { 1.0 / peak } else { 1.0 }
        } else {
            10f32.powf(clip.gain_db / 20.0)
        };
        let y = |sample: f32| center - (sample * gain).clamp(-1.0, 1.0) * half_height;
        let stroke = egui::Stroke::new(1.0_f32, crate::ui::theme::for_ui(ui).clip_waveform);
        let mut lines = Vec::new();
        let mut x = visible.min.x.floor();
        while x < visible.max.x {
            // Frames of the file under this pixel column.
            let start = first + ((x - clip_rect.min.x) * frames_per_pixel).max(0.0) as usize;
            let column_end = (first
                + ((x + 1.0 - clip_rect.min.x) * frames_per_pixel).ceil() as usize)
                .max(start + 1)
                .min(end);
            if let Some((lo, hi)) = peaks.range(start, column_end) {
                // At least a pixel tall, so silence still shows as a line.
                let (top, bottom) = (y(hi), y(lo).max(y(hi) + 1.0));
                lines.push(egui::Shape::line_segment(
                    [egui::pos2(x + 0.5, top), egui::pos2(x + 0.5, bottom)],
                    stroke,
                ));
            }
            x += 1.0;
        }
        ui.painter().with_clip_rect(visible).extend(lines);
    }

    fn handle_drag_and_drop(
        state: &mut DawState,
        engine_handle: &mut AudioEngineHandle,
        ui: &mut egui::Ui,
        timeline_rect: egui::Rect,
    ) {
        let interact_pos = ui.input(|i| i.pointer.interact_pos());
        // Draw drag preview
        if let Some(pointer_pos) = interact_pos {
            Self::draw_drag_preview(state, ui, pointer_pos, timeline_rect);

            Self::follow_gain_drag(state, ui);
            clip_edit::send_gain_drag(state, engine_handle);
            if let Some(drag) = &mut state.interaction.clip_edit {
                if let Some(origin) = ui.input(|i| i.pointer.press_origin()) {
                    let pixels = pointer_pos.x - origin.x;
                    drag.delta = pixels_to_samples(pixels, state.viewport.zoom, state.sample_rate);
                }
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                clip_edit::send(state, engine_handle);
            }
        }

        // Complete drag or resize on mouse release. Released outside the window, the release
        // itself may never arrive: the button no longer being down ends the drag too.
        let released = ui.input(|i| i.pointer.any_released() || !i.pointer.primary_down());
        if !released {
            return;
        }
        state.interaction.gain_drag = None;
        state.interaction.clip_edit = None;
        let Some(pointer_pos) = interact_pos else {
            // Nowhere to drop it: the drag is called off.
            state.interaction.dragging_clip = None;
            state.interaction.dragging_element = None;
            state.interaction.resizing_element = None;
            return;
        };
        if state.interaction.dragging_clip.is_some() {
            DragDropHandler::complete_clip_drag(
                state,
                engine_handle,
                pointer_pos.to_core(),
                timeline_rect.to_core(),
            );
        } else if state.interaction.dragging_element.is_some() {
            DragDropHandler::complete_element_drag(
                state,
                engine_handle,
                pointer_pos.to_core(),
                timeline_rect.to_core(),
            );
        } else if state.interaction.resizing_element.is_some() {
            DragDropHandler::complete_element_resize(
                state,
                engine_handle,
                pointer_pos.to_core(),
                timeline_rect.to_core(),
            );
        }
    }

    /// Outline where the clip or element being dragged would land.
    fn draw_drag_preview(
        state: &DawState,
        ui: &mut egui::Ui,
        pointer_pos: egui::Pos2,
        timeline_rect: egui::Rect,
    ) {
        // Draw clip drag preview: where the clip will land, and the element's new outline
        // if the drag stretches it.
        if let Some(drag_state) = &state.interaction.dragging_clip {
            let Some(drop) = drag_drop::plan_clip_drop(
                state,
                drag_state.clip_id,
                pointer_pos.to_core() - drag_state.offset,
                timeline_rect.to_core(),
            ) else {
                return;
            };
            let view = state.timeline_view(timeline_rect.to_core());
            let x = |t: u64| {
                view.rect.min.x
                    + (t as i64 - view.view_offset_samples) as f32 * view.zoom
                        / view.sample_rate as f32
            };
            let track_top = track_top_y(
                drop.track_index,
                timeline_rect.to_core(),
                state.config.ruler_height,
                state.config.track_height,
            );
            let padding = state.config.clip_padding * 2.0;
            let clip_start = drop.element_start + drop.offset;
            let preview_rect = egui::Rect::from_min_max(
                egui::pos2(x(clip_start), track_top + padding),
                egui::pos2(
                    x(clip_start + drop.clip_length),
                    track_top + state.config.track_height - padding,
                ),
            );
            ui.painter().rect_stroke(
                preview_rect,
                5.0,
                egui::Stroke::new(2.0_f32, egui::Color32::YELLOW),
                egui::StrokeKind::Middle,
            );
            if let Some(stretch) = drop.stretch {
                let outline = egui::Rect::from_min_max(
                    egui::pos2(x(stretch.start), track_top + state.config.element_padding),
                    egui::pos2(
                        x(stretch.start + stretch.duration),
                        track_top + state.config.track_height - state.config.element_padding,
                    ),
                );
                ui.painter().rect_stroke(
                    outline,
                    3.0,
                    egui::Stroke::new(2.0_f32, egui::Color32::LIGHT_BLUE),
                    egui::StrokeKind::Middle,
                );
            }
            return;
        }

        // Draw element drag preview
        if let Some(drag_state) = &state.interaction.dragging_element {
            let new_element_pos = pointer_pos - drag_state.offset.to_egui();

            // Find the element being dragged to get its dimensions
            if let Some(current_cue) = state.current_cue() {
                for layer in &current_cue.layers {
                    for element in &layer.elements {
                        if element.id == drag_state.element_id {
                            let samples_to_pixels = state.viewport.zoom / state.sample_rate as f32;
                            let element_width = if element.duration_samples == 0 {
                                200.0 // Default width for auto-sized elements
                            } else {
                                element.duration_samples as f32 * samples_to_pixels
                            };

                            let preview_rect = egui::Rect::from_min_size(
                                new_element_pos,
                                egui::vec2(element_width, state.config.track_height - 10.0),
                            );

                            ui.painter().rect_stroke(
                                preview_rect,
                                3.0,
                                egui::Stroke::new(2.0_f32, egui::Color32::LIGHT_BLUE),
                                egui::StrokeKind::Middle,
                            );
                            return;
                        }
                    }
                }
            }
        }
    }

    /// An Alt+drag on a clip: the gain follows the pointer up and down, in tenths of a
    /// decibel, whether or not the clip is still in view.
    fn follow_gain_drag(state: &mut DawState, ui: &egui::Ui) {
        if let Some(drag) = &mut state.interaction.gain_drag
            && let (Some(origin), Some(now)) =
                ui.input(|i| (i.pointer.press_origin(), i.pointer.interact_pos()))
        {
            let db = drag.start_db - (now.y - origin.y) * GAIN_DB_PER_PIXEL;
            let db = db.clamp(MIN_CLIP_GAIN_DB, opentone_runtime::handle::MAX_CLIP_GAIN_DB);
            drag.db = (db * 10.0).round() / 10.0;
        }
    }

    /// Calculate lane assignments for overlapping clips
    fn calculate_clip_lanes(element: &opentone_runtime::ElementInfo) -> HashMap<u64, usize> {
        let mut lanes = HashMap::new();
        let mut lane_ends: Vec<u64> = Vec::new(); // Track when each lane becomes available

        // Sort clips by start time
        let mut sorted_clips: Vec<_> = element.clips.iter().collect();
        sorted_clips.sort_by_key(|clip| clip.element_offset_samples);

        for clip in sorted_clips {
            let clip_start = clip.element_offset_samples;
            let clip_end = clip_start + clip.length_samples;

            // Find the first available lane
            let mut assigned_lane = None;
            for (lane_idx, &lane_end) in lane_ends.iter().enumerate() {
                if clip_start >= lane_end {
                    // This lane is available
                    assigned_lane = Some(lane_idx);
                    lane_ends[lane_idx] = clip_end;
                    break;
                }
            }

            // If no lane available, create a new one
            let lane = if let Some(lane) = assigned_lane {
                lane
            } else {
                lane_ends.push(clip_end);
                lane_ends.len() - 1
            };

            lanes.insert(clip.id, lane);
        }

        lanes
    }

    fn draw_playhead(state: &DawState, ui: &mut egui::Ui, timeline_rect: egui::Rect) {
        let samples_to_pixels = state.viewport.zoom / state.sample_rate as f32;
        // The game's, dimmer, under the editor's own.
        if let Some(game) = &state.game_view {
            let x = timeline_rect.min.x
                + (game.playhead as i64 - state.viewport.view_offset_samples) as f32
                    * samples_to_pixels;
            ui.painter().line_segment(
                [
                    egui::pos2(x, timeline_rect.top()),
                    egui::pos2(x, timeline_rect.bottom()),
                ],
                egui::Stroke::new(
                    2.0_f32,
                    crate::ui::theme::for_ui(ui).playhead.gamma_multiply(0.45),
                ),
            );
        }
        let playhead_x = timeline_rect.min.x
            + (state.playhead_position as i64 - state.viewport.view_offset_samples) as f32
                * samples_to_pixels;

        ui.painter().line_segment(
            [
                egui::pos2(playhead_x, timeline_rect.top()),
                egui::pos2(playhead_x, timeline_rect.bottom()),
            ],
            egui::Stroke::new(2.0_f32, crate::ui::theme::for_ui(ui).playhead),
        );
    }

    fn draw_loop_region(state: &DawState, ui: &mut egui::Ui, timeline_rect: egui::Rect) {
        if !state.loop_enabled || state.loop_end <= state.loop_start {
            return;
        }
        let samples_to_pixels = state.viewport.zoom / state.sample_rate as f32;
        let start_x = timeline_rect.min.x
            + (state.loop_start as i64 - state.viewport.view_offset_samples) as f32
                * samples_to_pixels;
        let end_x = timeline_rect.min.x
            + (state.loop_end as i64 - state.viewport.view_offset_samples) as f32
                * samples_to_pixels;
        let clamped_start = start_x.max(timeline_rect.min.x);
        let clamped_end = end_x.min(timeline_rect.max.x);
        if clamped_end <= clamped_start {
            return;
        }
        let rect = egui::Rect::from_min_max(
            egui::pos2(clamped_start, timeline_rect.top()),
            egui::pos2(clamped_end, timeline_rect.bottom()),
        );
        ui.painter().rect_filled(
            rect,
            0.0,
            egui::Color32::from_rgba_unmultiplied(50, 50, 150, 40),
        );
        // Draw handles
        let handle_color = egui::Color32::from_rgb(20, 20, 120);
        let handle_w = 4.0;
        ui.painter().rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(start_x - handle_w * 0.5, timeline_rect.top()),
                egui::pos2(start_x + handle_w * 0.5, timeline_rect.bottom()),
            ),
            0.0,
            handle_color,
        );
        ui.painter().rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(end_x - handle_w * 0.5, timeline_rect.top()),
                egui::pos2(end_x + handle_w * 0.5, timeline_rect.bottom()),
            ),
            0.0,
            handle_color,
        );
        // Length label (center)
        let loop_len_samples = state.loop_end - state.loop_start;
        let seconds = loop_len_samples as f64 / state.sample_rate as f64;
        let label = format!("Loop {:.3}s", seconds);
        ui.painter().text(
            egui::pos2(
                (clamped_start + clamped_end) / 2.0,
                timeline_rect.top() + timeline_marks::STRIP_HEIGHT + 2.0,
            ),
            egui::Align2::CENTER_TOP,
            label,
            egui::FontId::proportional(10.0),
            egui::Color32::from_rgb(10, 10, 80),
        );
    }

    /// Drags on the loop's ends (anywhere down the timeline, not with Shift, which draws a
    /// new range on the ruler), and Alt+click on the ruler, which moves the nearer end there.
    /// The drag is `state.interaction.loop_drag`; while it lasts no other drag starts.
    fn handle_loop_interaction(
        state: &mut DawState,
        engine_handle: &mut AudioEngineHandle,
        ui: &mut egui::Ui,
        timeline_rect: egui::Rect,
    ) {
        let pointer = ui.input(|i| i.pointer.clone());
        // Released, even outside the window (where `hover_pos()` is `None`), the drag ends.
        if !state.loop_enabled || pointer.primary_released() || !pointer.primary_down() {
            state.interaction.loop_drag = None;
        }
        if !state.loop_enabled {
            return;
        }
        let Some(pos) = pointer.hover_pos() else {
            return;
        };
        let x_of = |t: u64| {
            timeline_rect.min.x
                + (t as i64 - state.viewport.view_offset_samples) as f32 * state.viewport.zoom
                    / state.sample_rate as f32
        };
        let (start_x, end_x) = (x_of(state.loop_start), x_of(state.loop_end));
        let idle = state.interaction.is_idle();
        let shift = ui.input(|i| i.modifiers.shift);
        // On the timeline itself: not on the track headers beside it, nor on a window
        // over it.
        let in_timeline = ui.rect_contains_pointer(timeline_rect);
        if pointer.primary_pressed() && !shift && idle && in_timeline {
            // Within 6 px of an end; of both, the nearer.
            const GRAB: f32 = 6.0;
            let (to_start, to_end) = ((pos.x - start_x).abs(), (pos.x - end_x).abs());
            if to_start <= GRAB && to_start <= to_end {
                commands::begin_loop_drag(state, LoopEnd::Start);
            } else if to_end <= GRAB {
                commands::begin_loop_drag(state, LoopEnd::End);
            }
        }
        if state.interaction.loop_drag.is_some()
            && let Some(origin) = pointer.press_origin()
        {
            let delta = pixels_to_samples(pos.x - origin.x, state.viewport.zoom, state.sample_rate);
            commands::drag_loop(state, engine_handle, delta);
        }
        let ruler = egui::Rect::from_min_size(
            timeline_rect.min,
            egui::vec2(timeline_rect.width(), state.config.ruler_height),
        );
        let on_ruler = ui.rect_contains_pointer(ruler);
        if pointer.primary_pressed() && ui.input(|i| i.modifiers.alt) && on_ruler {
            let time = state.viewport.view_offset_samples
                + pixels_to_samples(
                    pos.x - timeline_rect.min.x,
                    state.viewport.zoom,
                    state.sample_rate,
                );
            if time >= 0 {
                commands::move_nearer_loop_end(state, engine_handle, time as u64);
            }
        }
    }

    fn draw_cue_indicator(state: &DawState, ui: &mut egui::Ui, timeline_rect: egui::Rect) {
        let cue_name = state.current_cue().map(|cue| match state.current_bank() {
            Some(bank) => format!("{} / {}", bank.name, cue.name),
            None => cue.name.clone(),
        });
        let indicator_text = cue_name
            .clone()
            .unwrap_or_else(|| "No cue selected (Select a cue to edit)".to_string());

        // Draw indicator in the top-right of the ruler area, after a music icon for a cue.
        let indicator_pos = egui::pos2(timeline_rect.max.x - 10.0, timeline_rect.min.y + 5.0);
        let text_rect = ui.painter().text(
            indicator_pos,
            egui::Align2::RIGHT_TOP,
            indicator_text,
            egui::FontId::proportional(11.0),
            crate::ui::theme::for_ui(ui).cue_indicator_text,
        );
        if cue_name.is_some() {
            let icon_rect = egui::Rect::from_min_size(
                egui::pos2(text_rect.min.x - 15.0, text_rect.min.y),
                egui::vec2(12.0, 12.0),
            );
            Icon::Music.paint(
                ui,
                icon_rect,
                crate::ui::theme::for_ui(ui).cue_indicator_text,
            );
        }
    }

    fn draw_no_cue_message(state: &DawState, ui: &mut egui::Ui, timeline_rect: egui::Rect) {
        let message_rect = egui::Rect::from_min_size(
            timeline_rect.min + egui::vec2(0.0, state.config.ruler_height),
            egui::vec2(
                timeline_rect.width(),
                timeline_rect.height() - state.config.ruler_height,
            ),
        );

        // Draw subtle background
        ui.painter()
            .rect_filled(message_rect, 0.0, crate::ui::theme::for_ui(ui).empty_cue_bg);

        // Draw message text in the center
        let text = if state.current_cue().is_none() {
            "Select a cue from the Bank Browser to view its timeline"
        } else {
            "Drag an audio file here to create the first track"
        };
        let font_id = egui::FontId::proportional(14.0);
        let text_color = crate::ui::theme::for_ui(ui).empty_cue_text;

        ui.painter().text(
            message_rect.center(),
            egui::Align2::CENTER_CENTER,
            text,
            font_id,
            text_color,
        );
    }
}

// Note: Seek message now emitted from parent caller after reading playhead change

/// The timeline position (in samples) under screen coordinate `x`.
fn time_at_x(state: &DawState, timeline_rect: egui::Rect, x: f32) -> u64 {
    let offset = pixels_to_samples(
        x - timeline_rect.min.x,
        state.viewport.zoom,
        state.sample_rate,
    );
    (state.viewport.view_offset_samples + offset).max(0) as u64
}

/// How an element's clips share its track: each clip's lane, how many lanes, and their
/// height and padding.
struct ClipLanes {
    of_clip: HashMap<u64, usize>,
    count: usize,
    height: f32,
    padding: f32,
}

impl ClipLanes {
    fn of(state: &DawState, element: &opentone_runtime::ElementInfo) -> Self {
        let of_clip = Timeline::calculate_clip_lanes(element);
        let count = of_clip.values().max().copied().unwrap_or(0) + 1;
        let height = state.config.track_height / count as f32;
        let share = if count > 1 { 0.15 } else { 0.25 };
        let padding = (state.config.clip_padding * 2.0).min(height * share);
        Self {
            of_clip,
            count,
            height,
            padding,
        }
    }
}

/// Where a clip is drawn: its rectangle, its lane of how many, the zoom, and the
/// timeline it is drawn in.
struct ClipPlace {
    rect: egui::Rect,
    lane: usize,
    lanes: usize,
    samples_per_pixel: f32,
    timeline: egui::Rect,
}
