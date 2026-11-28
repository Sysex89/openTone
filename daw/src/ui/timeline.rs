use crate::{
    AudioEngineHandle,
    handlers::{
        clip_edit, commands,
        drag_drop::{self, DragDropHandler},
        selection::SelectionHandler,
    },
    state::{DawState, GainDragState, MenuTarget},
    ui::inspector::MIN_CLIP_GAIN_DB,
    ui::{
        colors::*, context_menu::ContextMenu, icons::Icon, timeline_marks, timeline_navigation,
        track_headers::TrackHeaders,
    },
    utils::coordinates::*,
    utils::geometry::Pos,
    utils::time_format::*,
};
use eframe::egui;
use std::collections::HashMap;
use std::sync::Arc;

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
                pos.into(),
                response.response.rect.into(),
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
            .rect_filled(timeline_rect, 0.0, state.theme.timeline_bg);

        // Visual cue for dropping
        if inner_response.dnd_hover_payload::<Arc<String>>().is_some() {
            ui.painter()
                .rect_filled(timeline_rect, 0.0, state.theme.dnd_hover_overlay);
        }

        // Move the view: follow the playhead, then wheel/touchpad scrolling and zooming.
        state.viewport.timeline_rect = timeline_rect.into();
        timeline_navigation::follow_playhead(state);
        timeline_navigation::handle_scroll_and_zoom(state, ui, inner_response);
        timeline_navigation::handle_middle_drag(state, ui, inner_response);

        // The connected game's music, if it plays this cue.
        state.game_view = state
            .current_bank()
            .zip(state.current_cue())
            .map(|(bank, cue)| (bank.name.clone(), cue.name.clone()))
            .and_then(|(bank, cue)| {
                crate::ui::game_panel::game_on_cue(state, &bank, &cue, state.sample_rate)
            });

        // Draw time ruler
        Self::draw_time_ruler(state, engine_handle, ui, timeline_rect);

        // Draw vertical grid lines at snap interval (beneath tracks but above background)
        Self::draw_snap_grid(state, ui, timeline_rect);

        // Draw cue indicator
        Self::draw_cue_indicator(state, ui, timeline_rect);

        // Determine number of layers
        let layer_count = state.current_cue().map(|c| c.layers.len()).unwrap_or(0);
        // Draw tracks, elements, and clips (now from selected cue)
        if layer_count == 0 {
            Self::draw_no_cue_message(state, ui, timeline_rect);
        } else {
            Self::draw_tracks_and_clips(state, ui, timeline_rect);
        }
        timeline_marks::draw_marker_lines(state, ui, timeline_rect);

        // Handle drag and drop
        Self::handle_drag_and_drop(state, engine_handle, ui, timeline_rect);

        // Draw playhead
        Self::draw_playhead(state, ui, timeline_rect);
        // Draw loop range if enabled
        Self::draw_loop_region(state, ui, timeline_rect);
        Self::handle_loop_interaction(state, engine_handle, ui, timeline_rect);
    }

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

        let ruler_response = ui.interact(
            ruler_rect,
            ui.scope_id().with("ruler"),
            egui::Sense::click_and_drag(),
        );

        // Press or drag with the primary button to move the playhead; Shift+drag to draw a
        // loop range; right-click for the ruler's menu.
        let anchor_id = ui.scope_id().with("ruler_loop_anchor");
        // From where the button went down: a drag is only recognised once the pointer has
        // moved a little.
        if ruler_response.drag_started_by(egui::PointerButton::Primary)
            && ui.input(|i| i.modifiers.shift)
            && let Some(pos) = ui.input(|i| i.pointer.press_origin())
        {
            let anchor = time_at_x(state, timeline_rect, pos.x);
            ui.memory_mut(|m| m.data.insert_temp(anchor_id, anchor));
        }
        let loop_anchor: Option<u64> = ui.memory(|m| m.data.get_temp(anchor_id));
        if let Some(anchor) = loop_anchor {
            if ruler_response.dragged()
                && let Some(pos) = ruler_response.interact_pointer_pos()
            {
                let time = time_at_x(state, timeline_rect, pos.x);
                if time != anchor {
                    commands::set_loop_range(state, engine_handle, anchor, time);
                }
            }
            if !ruler_response.dragged() {
                ui.memory_mut(|m| m.data.remove::<u64>(anchor_id));
            }
        }
        if ruler_response.clicked_by(egui::PointerButton::Secondary)
            && let Some(pos) = ruler_response.interact_pointer_pos()
        {
            let time = time_at_x(state, timeline_rect, pos.x);
            ContextMenu::open(state, pos, MenuTarget::Ruler { time });
        }
        if ruler_response.is_pointer_button_down_on()
            && loop_anchor.is_none()
            && !ui.input(|i| i.modifiers.shift)
            && ui.input(|i| i.pointer.primary_down())
            && let Some(pos) = ruler_response.hover_pos()
        {
            let x_in_widget = pos.x - timeline_rect.min.x;
            let new_playhead_samples = state.viewport.view_offset_samples
                + pixels_to_samples(x_in_widget, state.viewport.zoom, state.sample_rate);
            if new_playhead_samples >= 0 {
                state.playhead_position = new_playhead_samples as u64;
                engine_handle.send(runtime::EngineMessage::Seek(state.playhead_position));
            }
        }

        // Draw ruler ticks and labels
        let samples_per_second = state.sample_rate as f64;
        let view_start_seconds = state.viewport.view_offset_samples as f64 / samples_per_second;
        let view_end_seconds =
            view_start_seconds + (timeline_rect.width() as f64 / state.viewport.zoom as f64);

        let major_tick_interval = calculate_major_tick_interval(state.viewport.zoom);
        let minor_tick_interval = calculate_minor_tick_interval(major_tick_interval);
        let first_major_tick =
            (view_start_seconds / major_tick_interval).ceil() * major_tick_interval;

        for i in 0..((view_end_seconds - first_major_tick) / minor_tick_interval) as i32 {
            let time = first_major_tick + i as f64 * minor_tick_interval;
            let x = timeline_rect.min.x
                + ((time - view_start_seconds) * state.viewport.zoom as f64) as f32;

            if x > timeline_rect.max.x {
                break;
            }

            let is_major_tick = (i % 4) == 0;
            let tick_height = if is_major_tick { 10.0 } else { 5.0 };
            let y_start = ruler_rect.bottom() - tick_height;

            ui.painter().line_segment(
                [egui::pos2(x, y_start), egui::pos2(x, ruler_rect.bottom())],
                egui::Stroke::new(1.0_f32, state.theme.ruler_lines),
            );

            if is_major_tick {
                ui.painter().text(
                    egui::pos2(x + 3.0, y_start - 12.0),
                    egui::Align2::LEFT_TOP,
                    format_time_ruler(time),
                    egui::FontId::proportional(10.0),
                    state.theme.ruler_text,
                );
            }
        }

        // Bars and beats of the tempo map, along the ruler's bottom edge: bar lines long and
        // numbered, beats short.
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
                egui::Stroke::new(1.0_f32, state.theme.marker),
            );
            if bar_line && x - last_label > 24.0 {
                ui.painter().text(
                    egui::pos2(x + 2.0, ruler_rect.bottom() - 1.0),
                    egui::Align2::LEFT_BOTTOM,
                    beat.bar.to_string(),
                    egui::FontId::proportional(8.0),
                    state.theme.marker,
                );
                last_label = x;
            }
        }

        ui.painter().rect_stroke(
            ruler_rect,
            0.0,
            egui::Stroke::new(1.0_f32, state.theme.track_separator),
            egui::StrokeKind::Middle,
        );
        // Markers and jump regions along its top, over the ruler's own clicks.
        timeline_marks::show(state, engine_handle, ui, timeline_rect);
    }

    fn draw_snap_grid(state: &DawState, ui: &mut egui::Ui, timeline_rect: egui::Rect) {
        if !state.snap_enabled {
            return;
        }
        let snapper = state.snapper();
        if let Some(grid) = &snapper.beats {
            let samples_to_pixels = state.viewport.zoom / state.sample_rate as f32;
            let grid_color = egui::Color32::from_rgba_unmultiplied(0, 0, 0, 25);
            let view_start = state.viewport.view_offset_samples.max(0) as u64;
            let view_end =
                view_start + (timeline_rect.width() / samples_to_pixels).max(0.0) as u64 + 1;
            for p in grid.points_in(view_start, view_end) {
                let x = timeline_rect.min.x
                    + (p as i64 - state.viewport.view_offset_samples) as f32 * samples_to_pixels;
                if x < timeline_rect.min.x || x > timeline_rect.max.x {
                    continue;
                }
                ui.painter().line_segment(
                    [
                        egui::pos2(x, timeline_rect.min.y + state.config.ruler_height),
                        egui::pos2(x, timeline_rect.max.y),
                    ],
                    egui::Stroke::new(1.0_f32, grid_color),
                );
            }
            return;
        }
        if state.snap_interval_samples == 0 {
            return;
        }
        // Compute visible sample range
        let samples_per_pixel = state.sample_rate as f32 / state.viewport.zoom;
        let view_start = state.viewport.view_offset_samples.max(0) as u64;
        let view_samples = (timeline_rect.width() * samples_per_pixel) as u64;
        let view_end = view_start + view_samples;
        let interval = state.snap_interval_samples;
        // Find first grid line >= view_start
        let first = if view_start.is_multiple_of(interval) {
            view_start
        } else {
            (view_start / interval + 1) * interval
        };
        let samples_to_pixels = state.viewport.zoom / state.sample_rate as f32;
        let mut x_sample = first;
        let grid_color = egui::Color32::from_rgba_unmultiplied(0, 0, 0, 25);
        while x_sample < view_end {
            let x = timeline_rect.min.x
                + (x_sample as i64 - state.viewport.view_offset_samples) as f32 * samples_to_pixels;
            ui.painter().line_segment(
                [
                    egui::pos2(x, timeline_rect.min.y + state.config.ruler_height),
                    egui::pos2(x, timeline_rect.max.y),
                ],
                egui::Stroke::new(1.0_f32, grid_color),
            );
            x_sample += interval;
        }
    }

    fn draw_tracks_and_clips(state: &mut DawState, ui: &mut egui::Ui, timeline_rect: egui::Rect) {
        // Clone the layers to avoid borrow checker issues
        let layers = if let Some(current_cue) = state.current_cue() {
            current_cue.layers.clone()
        } else {
            vec![]
        };

        for (track_idx, track_data) in layers.into_iter().enumerate() {
            let track_top = track_top_y(
                track_idx,
                timeline_rect.into(),
                state.config.ruler_height,
                state.config.track_height,
            );

            let track_rect = egui::Rect::from_min_size(
                egui::pos2(timeline_rect.min.x, track_top),
                egui::vec2(timeline_rect.width(), state.config.track_height),
            );

            // Draw track background
            let bg_color = track_background_color(track_idx, &state.theme);
            ui.painter().rect_filled(track_rect, 0.0, bg_color);
            ui.painter().line_segment(
                [track_rect.left_top(), track_rect.right_top()],
                egui::Stroke::new(1.0_f32, state.theme.track_separator),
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

            // Draw elements and their clips
            Self::draw_elements_for_track(state, ui, &track_data, track_top, timeline_rect);
        }
    }

    fn draw_elements_for_track(
        state: &mut DawState,
        ui: &mut egui::Ui,
        track: &runtime::LayerInfo,
        track_top: f32,
        timeline_rect: egui::Rect,
    ) {
        for element in &track.elements {
            // Draw element background
            let element_rect: egui::Rect = calculate_element_rect(
                &state.timeline_view(timeline_rect.into()),
                element.start_time_samples,
                element.duration_samples,
                track_top,
                state.config.track_height,
                state.config.element_padding,
            )
            .into();

            let element_response = ui.interact(
                element_rect,
                ui.scope_id().with(("element", element.id)),
                egui::Sense::click_and_drag(),
            );

            if element_response.clicked() {
                let ctrl_held = ui.input(|i| i.modifiers.ctrl);
                SelectionHandler::select_element_with_modifiers(state, element.id, ctrl_held);
            }

            // Check for element edge detection and start appropriate interaction
            // Measured from where the button went down: egui reports the drag only once the
            // pointer has moved a few pixels, and the element must not lag by that much.
            if element_response.drag_started_by(egui::PointerButton::Primary)
                && let Some(pointer_pos) = ui
                    .input(|i| i.pointer.press_origin())
                    .or(element_response.interact_pointer_pos())
            {
                // Check if we're near an element edge for resizing
                let edge_tolerance = 5.0; // pixels
                if let Some(edge) = check_element_edge(
                    &state.timeline_view(timeline_rect.into()),
                    pointer_pos.x,
                    element.start_time_samples,
                    element.duration_samples,
                    edge_tolerance,
                ) {
                    // Start resize operation
                    DragDropHandler::start_element_resize(state, element.id, edge);
                } else {
                    // Start drag operation
                    DragDropHandler::start_element_drag(
                        state,
                        element.id,
                        pointer_pos.into(),
                        element_rect.min.into(),
                    );
                }
            }

            if element_response.clicked_by(egui::PointerButton::Secondary)
                && let Some(click_pos) = element_response.interact_pointer_pos()
            {
                SelectionHandler::select_element_for_menu(state, element.id);
                let target = MenuTarget::Element {
                    element_id: element.id,
                };
                ContextMenu::open(state, click_pos, target);
            }

            let element_color = if state.selection.selected_element_id == Some(element.id) {
                state.theme.element_bg_selected
            } else if state.selection.selected_element_ids.contains(&element.id) {
                // Multi-selected but not primary selection
                state.theme.element_bg_multi
            } else {
                state.theme.element_bg
            };

            ui.painter().rect_filled(element_rect, 3.0, element_color);

            // Draw element name
            let name_color = if state.selection.selected_element_id == Some(element.id)
                || state.selection.selected_element_ids.contains(&element.id)
            {
                state.theme.element_text_selected
            } else {
                state.theme.element_name_text
            };
            // A linked element says so, with how many share its contents.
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
            let name_rect = ui.painter().text(
                egui::pos2(element_rect.min.x + 5.0, element_rect.min.y + 2.0),
                egui::Align2::LEFT_TOP,
                title,
                egui::FontId::proportional(9.0),
                name_color,
            );
            // Which pass through the element playback is on.
            if let Some(activity) = state.element_activity.get(&element.id)
                && activity.pass > 0
            {
                ui.painter().text(
                    egui::pos2(name_rect.max.x + 6.0, element_rect.min.y + 2.0),
                    egui::Align2::LEFT_TOP,
                    format!("pass {}", activity.pass),
                    egui::FontId::proportional(9.0),
                    state.theme.pass_text,
                );
            }

            // Draw element type indicator
            let type_str = element.element_type.abbreviation();

            ui.painter().text(
                egui::pos2(element_rect.max.x - 5.0, element_rect.min.y + 2.0),
                egui::Align2::RIGHT_TOP,
                type_str,
                egui::FontId::proportional(8.0),
                state.theme.element_type_text,
            );

            // Draw overlap indicator if clips are stacked
            let clip_lanes = Self::calculate_clip_lanes(element);
            let num_lanes = clip_lanes.values().max().copied().unwrap_or(0) + 1;
            if num_lanes > 1 {
                // Draw stacked indicator
                ui.painter().text(
                    egui::pos2(element_rect.max.x - 35.0, element_rect.min.y + 2.0),
                    egui::Align2::RIGHT_TOP,
                    format!("{num_lanes} lanes"),
                    egui::FontId::proportional(8.0),
                    state.theme.stack_indicator_text,
                );
            }

            // Draw clips for this element
            Self::draw_clips_for_element(state, ui, element, track_top, timeline_rect);
        }
    }

    fn draw_clips_for_element(
        state: &mut DawState,
        ui: &mut egui::Ui,
        element: &runtime::ElementInfo,
        track_top: f32,
        timeline_rect: egui::Rect,
    ) {
        // Calculate lanes for overlapping clips
        let clip_lanes = Self::calculate_clip_lanes(element);
        let num_lanes = clip_lanes.values().max().copied().unwrap_or(0) + 1;
        let lane_height = if num_lanes > 1 {
            state.config.track_height / num_lanes as f32
        } else {
            state.config.track_height
        };

        // Draw lane dividers if there are multiple lanes
        if num_lanes > 1 {
            for i in 1..num_lanes {
                let y = track_top + (i as f32 * lane_height);
                let element_rect: egui::Rect = calculate_element_rect(
                    &state.timeline_view(timeline_rect.into()),
                    element.start_time_samples,
                    element.duration_samples,
                    track_top,
                    state.config.track_height,
                    state.config.element_padding,
                )
                .into();

                // Draw a subtle line to separate lanes
                ui.painter().line_segment(
                    [
                        egui::pos2(element_rect.min.x, y),
                        egui::pos2(element_rect.max.x, y),
                    ],
                    egui::Stroke::new(0.5_f32, state.theme.lane_divider),
                );
            }
        }

        let chosen = state
            .element_activity
            .get(&element.id)
            .map_or(0, |a| a.clips);
        let clip_padding = if num_lanes > 1 {
            (state.config.clip_padding * 2.0).min(lane_height * 0.15)
        } else {
            (state.config.clip_padding * 2.0).min(lane_height * 0.25)
        };
        for (index, clip) in element.clips.iter().enumerate() {
            let is_chosen = index < 64 && chosen & (1 << index) != 0;
            // What the connected game's element of this name chose.
            let game_chose = state.game_view.as_ref().is_some_and(|game| {
                game.chosen
                    .iter()
                    .any(|(name, clips)| *name == element.name && clips.contains(&clip.name))
            });
            let lane = clip_lanes.get(&clip.id).copied().unwrap_or(0);
            let lane_offset = lane as f32 * lane_height;
            // Calculate absolute clip position: element start + clip offset
            let clip_absolute_start = element.start_time_samples + clip.element_offset_samples;

            let clip_rect: egui::Rect = calculate_clip_rect(
                &state.timeline_view(timeline_rect.into()),
                clip_absolute_start,
                clip.length_samples,
                track_top + lane_offset,
                lane_height,
                clip_padding,
            )
            .into();

            // Skip clips not in view
            if clip_rect.max.x < timeline_rect.min.x || clip_rect.min.x > timeline_rect.max.x {
                continue;
            }

            let clip_response = ui
                .interact(
                    clip_rect,
                    ui.scope_id().with(clip.id),
                    egui::Sense::click_and_drag(),
                )
                .on_hover_text(
                    "Drag to move · Alt+drag up or down to set the gain · drag an edge to \
                     trim · drag a handle at a top corner to fade",
                );
            let samples_per_pixel = state.sample_rate as f32 / state.viewport.zoom;
            let part_at = |pos: egui::Pos2| {
                clip_edit::part_at(clip_rect.into(), clip, samples_per_pixel, pos.into())
            };
            if clip_response
                .hover_pos()
                .is_some_and(|pos| part_at(pos).is_some())
            {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }

            if clip_response.is_pointer_button_down_on() {
                SelectionHandler::select_clip(state, clip.id);
            }
            if clip_response.clicked_by(egui::PointerButton::Secondary)
                && let Some(click_pos) = clip_response.interact_pointer_pos()
            {
                ContextMenu::open(state, click_pos, MenuTarget::Clip { clip_id: clip.id });
            }

            let alt_held = ui.input(|i| i.modifiers.alt);
            // An edge or fade handle, where the button went down.
            let grabbed = ui
                .input(|i| i.pointer.press_origin())
                .and_then(part_at)
                .filter(|_| clip_response.drag_started_by(egui::PointerButton::Primary));
            if let Some(part) = grabbed {
                clip_edit::begin(state, clip, element.start_time_samples, part);
            } else if clip_response.drag_started_by(egui::PointerButton::Primary) && alt_held {
                // Alt+drag sets the gain instead of moving the clip.
                let start_db = clip.gain_db.max(MIN_CLIP_GAIN_DB);
                state.interaction.gain_drag = Some(GainDragState {
                    clip_id: clip.id,
                    start_db,
                    db: start_db,
                    sent_db: None,
                });
            } else if clip_response.drag_started_by(egui::PointerButton::Primary) {
                // From where the button went down (see the element drag above).
                let pointer_pos = ui
                    .input(|i| i.pointer.press_origin().or(i.pointer.interact_pos()))
                    .unwrap_or_default();
                // Store lane info in drag state for proper preview rendering
                DragDropHandler::start_clip_drag_with_lane(
                    state,
                    clip.id,
                    pointer_pos.into(),
                    clip_rect.min.into(),
                    lane,
                    num_lanes,
                );
            }

            let is_being_dragged = state
                .interaction
                .dragging_clip
                .as_ref()
                .is_some_and(|drag_state| drag_state.clip_id == clip.id);

            let fill_color = if state.selection.selected_clip_id == Some(clip.id) {
                state.theme.clip_bg_selected
            } else {
                state.theme.clip_bg
            };
            // A missing file shows red; clips of an unloaded bank (no audio in memory) faded.
            let missing = commands::is_missing(state, &clip.asset_id);
            let fill_color = if missing {
                state.theme.clip_missing_bg
            } else if clip.is_loaded {
                fill_color
            } else {
                fill_color.gamma_multiply(0.4)
            };

            let (stroke_width, stroke_color) = if is_being_dragged {
                (1.0, state.theme.clip_dragging_stroke)
            } else if is_chosen {
                // The clip its element is playing (or would play here) on this pass.
                (2.5, state.theme.clip_playing_stroke)
            } else {
                (1.0, state.theme.clip_stroke)
            };

            ui.painter().rect_filled(clip_rect, 5.0, fill_color);
            if clip.is_loaded {
                Self::draw_waveform(state, ui, clip, clip_rect, timeline_rect);
            }
            let show_handles =
                clip_response.hovered() || state.selection.selected_clip_id == Some(clip.id);
            Self::draw_fades(state, ui, clip, clip_rect, samples_per_pixel, show_handles);
            ui.painter().rect_stroke(
                clip_rect,
                5.0,
                egui::Stroke::new(stroke_width, stroke_color),
                egui::StrokeKind::Middle,
            );
            if game_chose {
                ui.painter().rect_stroke(
                    clip_rect.shrink(3.0),
                    4.0,
                    egui::Stroke::new(1.5, state.theme.marker),
                    egui::StrokeKind::Middle,
                );
            }

            // While Alt+dragging its gain: follow the pointer up and down, and show the value.
            if let Some(drag) = &mut state.interaction.gain_drag
                && drag.clip_id == clip.id
            {
                if let (Some(origin), Some(now)) =
                    ui.input(|i| (i.pointer.press_origin(), i.pointer.interact_pos()))
                {
                    let db = drag.start_db - (now.y - origin.y) * GAIN_DB_PER_PIXEL;
                    // In tenths of a decibel.
                    drag.db = (db.clamp(MIN_CLIP_GAIN_DB, runtime::handle::MAX_CLIP_GAIN_DB)
                        * 10.0)
                        .round()
                        / 10.0;
                }
                ui.painter().text(
                    egui::pos2(clip_rect.max.x + 4.0, clip_rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    format!("{:+.1} dB", drag.db),
                    egui::FontId::proportional(12.0),
                    state.theme.clip_playing_stroke,
                );
            }

            // A missing file: a warning icon before the name, and the reason after it.
            let mut name_pos = clip_rect.min + egui::vec2(5.0, 5.0);
            let name = if missing {
                let icon_rect = egui::Rect::from_min_size(name_pos, egui::vec2(12.0, 12.0));
                Icon::Warning.paint(ui, icon_rect, state.theme.clip_text);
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
                state.theme.clip_text,
            );
        }
    }

    /// The clip's fades as curves over it (gain rising from its bottom edge to its top), and
    /// with `handles`, the handles that set them.
    fn draw_fades(
        state: &DawState,
        ui: &egui::Ui,
        clip: &runtime::ClipInfo,
        rect: egui::Rect,
        samples_per_pixel: f32,
        handles: bool,
    ) {
        let (fade_in, fade_out) = clip_edit::fade_handles(rect.into(), clip, samples_per_pixel);
        let stroke = egui::Stroke::new(1.5, state.theme.clip_playing_stroke);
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
                painter.rect_filled(handle, 1.0, state.theme.clip_playing_stroke);
            }
        }
    }

    /// Send the gain an Alt+drag has reached, if it changed. Every change after the first
    /// joins the first's undo step, so the whole drag undoes at once.
    fn send_gain_drag(state: &mut DawState, engine: &mut AudioEngineHandle) {
        let Some(drag) = &mut state.interaction.gain_drag else {
            return;
        };
        if drag.sent_db == Some(drag.db) || (drag.sent_db.is_none() && drag.db == drag.start_db) {
            return;
        }
        if drag.sent_db.is_some() {
            engine.continue_undo_step();
        }
        engine.send(runtime::EngineMessage::SetClipGain {
            clip_id: drag.clip_id,
            gain_db: drag.db,
        });
        drag.sent_db = Some(drag.db);
    }

    /// The clip's audio as one vertical min/max line per pixel column, scaled by its gain
    /// (or, normalised, to the peak of the part it plays), once its overview has been
    /// computed. A silenced clip draws its centre line either way.
    fn draw_waveform(
        state: &DawState,
        ui: &egui::Ui,
        clip: &runtime::ClipInfo,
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
        let stroke = egui::Stroke::new(1.0_f32, state.theme.clip_waveform);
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

            Self::send_gain_drag(state, engine_handle);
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
                pointer_pos.into(),
                timeline_rect.into(),
            );
        } else if state.interaction.dragging_element.is_some() {
            DragDropHandler::complete_element_drag(
                state,
                engine_handle,
                pointer_pos.into(),
                timeline_rect.into(),
            );
        } else if state.interaction.resizing_element.is_some() {
            DragDropHandler::complete_element_resize(
                state,
                engine_handle,
                pointer_pos.into(),
                timeline_rect.into(),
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
                Pos::from(pointer_pos) - drag_state.offset,
                timeline_rect.into(),
            ) else {
                return;
            };
            let view = state.timeline_view(timeline_rect.into());
            let x = |t: u64| {
                view.rect.min.x
                    + (t as i64 - view.view_offset_samples) as f32 * view.zoom
                        / view.sample_rate as f32
            };
            let track_top = track_top_y(
                drop.track_index,
                timeline_rect.into(),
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
            let new_element_pos = pointer_pos - egui::Vec2::from(drag_state.offset);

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

    /// Calculate lane assignments for overlapping clips
    fn calculate_clip_lanes(element: &runtime::ElementInfo) -> HashMap<u64, usize> {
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
                egui::Stroke::new(2.0_f32, state.theme.playhead.gamma_multiply(0.45)),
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
            egui::Stroke::new(2.0_f32, state.theme.playhead),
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

    fn handle_loop_interaction(
        state: &mut DawState,
        engine_handle: &mut AudioEngineHandle,
        ui: &mut egui::Ui,
        timeline_rect: egui::Rect,
    ) {
        let drag_start_id = ui.scope_id().with("loop_drag_start");
        let drag_end_id = ui.scope_id().with("loop_drag_end");
        let anchor_id = ui.scope_id().with("loop_drag_anchor");
        if !state.loop_enabled {
            ui.memory_mut(|m| {
                m.data.remove::<bool>(drag_start_id);
                m.data.remove::<bool>(drag_end_id);
                m.data.remove::<(f32, u64)>(anchor_id);
            });
            return;
        }
        let pointer = ui.input(|i| i.pointer.clone());
        // Always release the drag when the primary button is no longer held, even if the
        // pointer left the window (`hover_pos()` is `None`).
        if pointer.primary_released() || !pointer.primary_down() {
            ui.memory_mut(|m| {
                m.data.remove::<bool>(drag_start_id);
                m.data.remove::<bool>(drag_end_id);
                m.data.remove::<(f32, u64)>(anchor_id);
            });
        }
        let samples_to_pixels = state.viewport.zoom / state.sample_rate as f32;
        if let Some(pos) = pointer.hover_pos() {
            let start_x = timeline_rect.min.x
                + (state.loop_start as i64 - state.viewport.view_offset_samples) as f32
                    * samples_to_pixels;
            let end_x = timeline_rect.min.x
                + (state.loop_end as i64 - state.viewport.view_offset_samples) as f32
                    * samples_to_pixels;
            let handle_w = 6.0;
            let start_handle = egui::Rect::from_min_max(
                egui::pos2(start_x - handle_w, timeline_rect.top()),
                egui::pos2(start_x + handle_w, timeline_rect.bottom()),
            );
            let end_handle = egui::Rect::from_min_max(
                egui::pos2(end_x - handle_w, timeline_rect.top()),
                egui::pos2(end_x + handle_w, timeline_rect.bottom()),
            );
            let mut changed = false;
            // Shift+drag on the ruler draws a new range instead.
            let shift = ui.input(|i| i.modifiers.shift);
            let idle = state.interaction.dragging_clip.is_none()
                && state.interaction.dragging_element.is_none()
                && state.interaction.resizing_element.is_none()
                && state.interaction.clip_edit.is_none()
                && state.interaction.mark_drag.is_none()
                && state.interaction.context_menu.is_none();
            if pointer.primary_pressed() && !shift && idle {
                let in_start = start_handle.contains(pos);
                let in_end = end_handle.contains(pos);
                let pick_start =
                    in_start && (!in_end || (pos.x - start_x).abs() <= (pos.x - end_x).abs());
                if pick_start {
                    ui.memory_mut(|m| {
                        m.data.insert_temp::<bool>(drag_start_id, true);
                        m.data.remove::<bool>(drag_end_id);
                        m.data
                            .insert_temp::<(f32, u64)>(anchor_id, (pos.x, state.loop_start));
                    });
                } else if in_end {
                    ui.memory_mut(|m| {
                        m.data.insert_temp::<bool>(drag_end_id, true);
                        m.data.remove::<bool>(drag_start_id);
                        m.data
                            .insert_temp::<(f32, u64)>(anchor_id, (pos.x, state.loop_end));
                    });
                }
            }
            let dragging_start = ui
                .memory(|m| m.data.get_temp::<bool>(drag_start_id))
                .unwrap_or(false);
            let dragging_end = ui
                .memory(|m| m.data.get_temp::<bool>(drag_end_id))
                .unwrap_or(false);
            if (dragging_start || dragging_end)
                && let Some((anchor_x, anchor_sample)) =
                    ui.memory(|m| m.data.get_temp::<(f32, u64)>(anchor_id))
            {
                let delta_x = pos.x - anchor_x;
                let delta_samples =
                    (delta_x * (state.sample_rate as f32 / state.viewport.zoom)) as i64;
                if dragging_start {
                    let raw = (anchor_sample as i64 + delta_samples).max(0);
                    let snapped = state.snapper().snap(raw) as u64;
                    let new_start = snapped.min(state.loop_end.saturating_sub(1));
                    if new_start != state.loop_start && new_start < state.loop_end {
                        state.loop_start = new_start;
                        changed = true;
                    }
                } else if dragging_end {
                    let raw =
                        (anchor_sample as i64 + delta_samples).max((state.loop_start + 1) as i64);
                    let snapped = state.snapper().snap(raw) as u64;
                    let new_end = snapped.max(state.loop_start + 1);
                    if new_end != state.loop_end && new_end > state.loop_start {
                        state.loop_end = new_end;
                        changed = true;
                    }
                }
            }
            // Alt click fallback
            if pointer.primary_pressed()
                && ui.input(|i| i.modifiers.alt)
                && pos.y >= timeline_rect.top()
                && pos.y <= timeline_rect.top() + state.config.ruler_height
            {
                let clicked_samples = state.viewport.view_offset_samples
                    + ((pos.x - timeline_rect.min.x) / samples_to_pixels) as i64;
                if clicked_samples >= 0 {
                    let cs = clicked_samples as u64;
                    let dist_start = (cs as i64 - state.loop_start as i64).abs();
                    let dist_end = (cs as i64 - state.loop_end as i64).abs();
                    let snapped_cs = state.snapper().snap(cs as i64) as u64;
                    if dist_start <= dist_end {
                        state.loop_start = snapped_cs.min(state.loop_end.saturating_sub(1));
                    } else {
                        state.loop_end = snapped_cs.max(state.loop_start + 1);
                    }
                    changed = true;
                }
            }
            if changed {
                engine_handle.send(runtime::EngineMessage::SetLoopRange {
                    start: state.loop_start,
                    end: state.loop_end,
                });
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
            state.theme.cue_indicator_text,
        );
        if cue_name.is_some() {
            let icon_rect = egui::Rect::from_min_size(
                egui::pos2(text_rect.min.x - 15.0, text_rect.min.y),
                egui::vec2(12.0, 12.0),
            );
            Icon::Music.paint(ui, icon_rect, state.theme.cue_indicator_text);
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
            .rect_filled(message_rect, 0.0, state.theme.empty_cue_bg);

        // Draw message text in the center
        let text = if state.current_cue().is_none() {
            "Select a cue from the Bank Browser to view its timeline"
        } else {
            "Drag an audio file here to create the first track"
        };
        let font_id = egui::FontId::proportional(14.0);
        let text_color = state.theme.empty_cue_text;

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
