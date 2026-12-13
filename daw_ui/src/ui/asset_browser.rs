use crate::ui::colors::color_from_string;
use crate::ui::geometry::ToCore;
use crate::ui::icons::Icon;
use opentone_core::dialogs::FileDialogs;
use opentone_core::handlers::assets::{
    AssetUsage, asset_usage, file_name, pick_and_import, remove_assets,
};
use opentone_core::handlers::selection::SelectionHandler;
use opentone_core::state::DawState;
use std::collections::HashMap;
use std::sync::Arc;

pub struct AssetBrowser;

impl AssetBrowser {
    /// Draw the Assets pane inside a left-side [`egui::Panel`].
    pub fn show(
        state: &mut DawState,
        engine: &mut opentone_runtime::AudioEngineHandle,
        dialogs: &dyn FileDialogs,
        ui: &mut egui::Ui,
    ) {
        Self::show_with_hint(state, engine, dialogs, None, ui);
    }

    /// Draw the Assets pane inside a left-side [`egui::Panel`], optionally replacing the
    /// default drag-and-drop hint with a host-supplied `(label, hover_text)` note.
    pub fn show_with_hint(
        state: &mut DawState,
        engine: &mut opentone_runtime::AudioEngineHandle,
        dialogs: &dyn FileDialogs,
        drop_hint: Option<(&str, &str)>,
        ui: &mut egui::Ui,
    ) {
        egui::Panel::left("side_panel").show(ui, |ui| {
            Self::show_contents(state, engine, dialogs, drop_hint, ui);
        });
    }

    /// Draw the Assets pane into any host `Ui` (such as a dock tab or side panel).
    pub fn show_contents(
        state: &mut DawState,
        engine: &mut opentone_runtime::AudioEngineHandle,
        dialogs: &dyn FileDialogs,
        drop_hint: Option<(&str, &str)>,
        ui: &mut egui::Ui,
    ) {
        ui.push_id("asset_browser", |ui| {
            Self::contents(state, engine, dialogs, drop_hint, ui);
        });
    }

    fn contents(
        state: &mut DawState,
        engine: &mut opentone_runtime::AudioEngineHandle,
        dialogs: &dyn FileDialogs,
        drop_hint: Option<(&str, &str)>,
        ui: &mut egui::Ui,
    ) {
        ui.heading("Assets");

        // Import File button (WAV and Ogg Vorbis)
        if ui.button("Import File").clicked() {
            pick_and_import(state, dialogs);
        }
        if let Some((label, hover)) = drop_hint {
            ui.small(label).on_hover_text(hover);
        } else {
            ui.small("…or drop WAV/OGG files or folders onto the window");
        }

        let usage: HashMap<String, AssetUsage> = asset_usage(engine.session())
            .into_iter()
            .map(|(path, usage)| (path.to_string(), usage))
            .collect();
        let unused: Vec<String> = state
            .imported_assets
            .iter()
            .filter(|a| !usage.contains_key(a.as_str()))
            .cloned()
            .collect();
        let mut remove: Option<Vec<String>> = None;
        if ui
            .add_enabled(!unused.is_empty(), egui::Button::new("Remove unused"))
            .on_hover_text("Take the files no clip uses out of Assets")
            .on_disabled_hover_text("Every file in Assets is used by a clip")
            .clicked()
        {
            remove = Some(unused);
        }

        ui.separator();

        // Asset list with drag and drop
        egui::ScrollArea::vertical().show(ui, |ui| {
            for asset_id in &state.imported_assets.clone() {
                let name = file_name(asset_id);
                let label_text = name
                    .strip_suffix(".wav")
                    .or_else(|| name.strip_suffix(".WAV"))
                    .or_else(|| name.strip_suffix(".ogg"))
                    .or_else(|| name.strip_suffix(".OGG"))
                    .unwrap_or(name);
                let used = usage.get(asset_id).copied();

                let item_id = ui.scope_id().with(asset_id);
                let response = ui
                    .horizontal(|ui| {
                        Self::audition_button(ui, engine, asset_id);
                        // Right to left: the remove button, then the item in the rest.
                        let row = egui::vec2(ui.available_width(), ASSET_ROW_HEIGHT);
                        let layout = egui::Layout::right_to_left(egui::Align::Center);
                        ui.allocate_ui_with_layout(row, layout, |ui| {
                            if Self::remove_button(ui, used).clicked() {
                                remove = Some(vec![asset_id.clone()]);
                            }
                            // The drag source lays a drag-only widget over the tile, and
                            // egui gives no clicks to a widget under a drag-only one; so
                            // the drag source itself takes the clicks too.
                            let tile = ui
                                .dnd_drag_source(item_id, Arc::new(asset_id.clone()), |ui| {
                                    Self::draw_asset_item(ui, asset_id, label_text, used, state);
                                })
                                .response
                                .interact(egui::Sense::click());
                            tile.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::Button, true, label_text)
                            });
                            tile.on_hover_text(match used {
                                Some(usage) => in_use_text(Some(usage)),
                                None => "No clip uses this file".to_string(),
                            })
                        })
                        .inner
                    })
                    .inner;

                if response.clicked() {
                    SelectionHandler::handle_asset_click(state, asset_id);
                }
                response.context_menu(|ui| {
                    if ui
                        .add_enabled(used.is_none(), egui::Button::new("Remove from Assets"))
                        .on_disabled_hover_text(in_use_text(used))
                        .clicked()
                    {
                        remove = Some(vec![asset_id.clone()]);
                        ui.close();
                    }
                });
            }
        });
        if let Some(paths) = remove {
            remove_assets(state, engine, &paths);
        }
    }

    /// The button taking an asset out of the list; only for files no clip uses.
    fn remove_button(ui: &mut egui::Ui, used: Option<AssetUsage>) -> egui::Response {
        ui.add_enabled(
            used.is_none(),
            Icon::Close.button(ui, "Remove from Assets").small(),
        )
        .on_hover_text("Remove from Assets")
        .on_disabled_hover_text(in_use_text(used))
    }

    /// Import `paths` dropped from a file manager, placing them onto the track at `pointer`
    /// (if any), and write a summary to `state.status_message`.
    pub fn import_dropped_files(
        state: &mut DawState,
        engine: &mut opentone_runtime::AudioEngineHandle,
        paths: impl IntoIterator<Item = std::path::PathBuf>,
        pointer: Option<egui::Pos2>,
    ) {
        opentone_core::host::import_dropped_files(
            state,
            engine,
            paths,
            pointer.map(ToCore::to_core),
        );
    }

    /// Import files dropped onto the window from the file manager, placing them on the track
    /// they were dropped on, if any; and while files are being dragged over the window, say
    /// what dropping them will do.
    ///
    /// Pass `system_pointer` from a native host when its windowing backend omits the pointer
    /// position on OS drops; without a native window (as in tests), egui's pointer is used.
    pub fn accept_dropped_files(
        state: &mut DawState,
        engine: &mut opentone_runtime::AudioEngineHandle,
        ctx: &egui::Context,
        system_pointer: Option<egui::Pos2>,
    ) {
        let (hovering, dropped) = ctx.input(|i| {
            let paths = i
                .raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect::<Vec<_>>();
            (!i.raw.hovered_files.is_empty(), paths)
        });
        if !dropped.is_empty() {
            // The system's pointer; without a native window (tests), egui's.
            let pointer = system_pointer.or_else(|| {
                ctx.input(|i| i.viewport().inner_rect)
                    .is_none()
                    .then(|| ctx.input(|i| i.pointer.latest_pos()))
                    .flatten()
            });
            Self::import_dropped_files(state, engine, dropped, pointer);
        }
        if hovering {
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("file_drop_overlay"),
            ));
            let screen = ctx.viewport_rect();
            painter.rect_filled(screen, 0.0, egui::Color32::from_black_alpha(140));
            painter.text(
                screen.center(),
                egui::Align2::CENTER_CENTER,
                "Drop on a track to place the files there, anywhere else to add them to Assets",
                egui::FontId::proportional(24.0),
                egui::Color32::WHITE,
            );
        }
    }

    /// A play button to hear the file (from its start, over whatever plays); a stop button
    /// while it plays.
    fn audition_button(
        ui: &mut egui::Ui,
        engine: &mut opentone_runtime::AudioEngineHandle,
        asset_id: &str,
    ) {
        let playing = engine.previewing() == Some(asset_id);
        let (icon, name) = if playing {
            (Icon::Stop, "Stop listening")
        } else {
            (Icon::Play, "Listen")
        };
        let button = ui
            .add_sized([24.0, 40.0], icon.button(ui, name))
            .on_hover_text(name);
        if button.clicked() {
            if playing {
                engine.stop_preview();
            } else {
                engine.preview(asset_id);
            }
        }
    }

    /// Paint an asset's tile: its colour and name, dimmed and marked if no clip uses it.
    fn draw_asset_item(
        ui: &mut egui::Ui,
        asset_id: &str,
        label_text: &str,
        used: Option<AssetUsage>,
        state: &DawState,
    ) {
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), ASSET_ROW_HEIGHT),
            egui::Sense::hover(),
        );

        let is_selected = state.selection.selected_asset_id.as_deref() == Some(asset_id);
        let color = color_from_string(asset_id);
        let color = if used.is_some() {
            color
        } else {
            color.gamma_multiply(0.35)
        };

        ui.painter().rect_filled(rect, 5.0, color);

        if is_selected {
            ui.painter().rect_stroke(
                rect,
                5.0,
                egui::Stroke::new(2.0_f32, egui::Color32::YELLOW),
                egui::StrokeKind::Middle,
            );
        }

        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label_text,
            egui::FontId::proportional(14.0),
            egui::Color32::WHITE,
        );
        if used.is_none() {
            ui.painter().text(
                rect.right_bottom() + egui::vec2(-6.0, -4.0),
                egui::Align2::RIGHT_BOTTOM,
                "unused",
                egui::FontId::proportional(10.0),
                egui::Color32::from_gray(200),
            );
        }
    }
}
/// Height of a row of the asset list.
const ASSET_ROW_HEIGHT: f32 = 40.0;

/// What a file is used by, for hover text.
fn in_use_text(used: Option<AssetUsage>) -> String {
    match used {
        Some(AssetUsage { clips, cues }) => {
            format!("Used by {clips} clip(s) in {cues} cue(s): delete those first to remove it")
        }
        None => String::new(),
    }
}
