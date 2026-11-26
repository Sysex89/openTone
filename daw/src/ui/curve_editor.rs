//! A small graph for editing a volume curve: parameter value across, gain in decibels up.

use eframe::egui;
use runtime::VolumeCurve;

/// Highest gain the graph shows, in decibels.
const TOP_DB: f32 = 6.0;
/// Lowest gain the graph shows above silence, in decibels; the bottom edge is silence.
const BOTTOM_DB: f32 = -60.0;
/// Gains the graph marks with a line.
const GRID_DB: [f32; 5] = [0.0, -6.0, -12.0, -24.0, -48.0];
const HEIGHT: f32 = 130.0;
/// Radius of a point's handle, and how near the pointer must come to grab it.
const POINT_RADIUS: f32 = 4.0;
const GRAB_RADIUS: f32 = 8.0;

/// What an edit of the curve did.
pub struct CurveEdit {
    /// The points after it (parameter value, gain in decibels; minus infinity for silence).
    pub points: Vec<(f32, f32)>,
    /// True if it carries on a drag already under way (one undo step for the whole drag).
    pub continues: bool,
}

/// The curve through `points` over parameter values `range`, with `now` (the value the music
/// reads) marked. Drag a point to move it (to the bottom edge for silence), double-click to
/// add one, right-click one to remove it (one always stays). Returns the edit, if any.
pub fn curve_editor(
    ui: &mut egui::Ui,
    points: &[(f32, f32)],
    range: (f32, f32),
    now: Option<f32>,
) -> Option<CurveEdit> {
    let (lo, hi) = if range.1 > range.0 {
        range
    } else {
        (range.0, range.0 + 1.0)
    };
    let size = egui::vec2(ui.available_width().max(120.0), HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let plot = rect.shrink2(egui::vec2(POINT_RADIUS + 1.0, POINT_RADIUS + 1.0));
    let x_of = |value: f32| plot.left() + (value - lo) / (hi - lo) * plot.width();
    let value_of = |x: f32| (lo + (x - plot.left()) / plot.width() * (hi - lo)).clamp(lo, hi);
    let y_of = |db: f32| {
        let db = if db == f32::NEG_INFINITY {
            BOTTOM_DB
        } else {
            db.clamp(BOTTOM_DB, TOP_DB)
        };
        plot.bottom() - (db - BOTTOM_DB) / (TOP_DB - BOTTOM_DB) * plot.height()
    };
    // At the bottom edge (or below) a point is silent.
    let db_of = |y: f32| {
        let db = BOTTOM_DB + (plot.bottom() - y) / plot.height() * (TOP_DB - BOTTOM_DB);
        if db <= BOTTOM_DB + 0.5 {
            f32::NEG_INFINITY
        } else {
            ((db.min(TOP_DB)) * 10.0).round() / 10.0
        }
    };

    let visuals = ui.visuals().clone();
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3.0, visuals.extreme_bg_color);
    let grid = egui::Stroke::new(1.0, visuals.faint_bg_color);
    let font = egui::FontId::proportional(10.0);
    for db in GRID_DB {
        let y = y_of(db);
        painter.line_segment(
            [egui::pos2(plot.left(), y), egui::pos2(plot.right(), y)],
            grid,
        );
        painter.text(
            egui::pos2(plot.right(), y),
            egui::Align2::RIGHT_BOTTOM,
            format!("{db} dB"),
            font.clone(),
            visuals.weak_text_color(),
        );
    }
    painter.text(
        egui::pos2(plot.right(), plot.bottom()),
        egui::Align2::RIGHT_BOTTOM,
        "silent",
        font,
        visuals.weak_text_color(),
    );

    // The curve as the engine computes it, one segment per pixel column.
    let curve = VolumeCurve::new("", points.iter().copied());
    let stroke = egui::Stroke::new(1.5, visuals.selection.stroke.color);
    let line: Vec<egui::Pos2> = (0..=plot.width().ceil() as usize)
        .map(|i| {
            let x = plot.left() + i as f32;
            let gain = curve.gain(value_of(x));
            let db = if gain > 0.0 {
                20.0 * gain.log10()
            } else {
                f32::NEG_INFINITY
            };
            egui::pos2(x, y_of(db))
        })
        .collect();
    painter.add(egui::Shape::line(line, stroke));
    if let Some(now) = now {
        let x = x_of(now.clamp(lo, hi));
        painter.line_segment(
            [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
            egui::Stroke::new(1.0, visuals.warn_fg_color),
        );
    }

    let mut edited: Option<CurveEdit> = None;
    let mut remove = None;
    for (index, &(value, db)) in points.iter().enumerate() {
        let center = egui::pos2(x_of(value.clamp(lo, hi)), y_of(db));
        let handle = egui::Rect::from_center_size(center, egui::Vec2::splat(GRAB_RADIUS * 2.0));
        let point = ui
            .interact(
                handle,
                response.id.with(("point", index)),
                egui::Sense::click_and_drag(),
            )
            .on_hover_text(format!(
                "{value:.3}: {}. Drag to move, right-click to remove",
                if db == f32::NEG_INFINITY {
                    "silent".to_string()
                } else {
                    format!("{db:+.1} dB")
                }
            ));
        let hot = point.hovered() || point.dragged();
        painter.circle(
            center,
            POINT_RADIUS,
            if hot {
                visuals.selection.stroke.color
            } else {
                visuals.widgets.inactive.fg_stroke.color
            },
            egui::Stroke::NONE,
        );
        if point.dragged()
            && let Some(pos) = point.interact_pointer_pos()
        {
            // Between its neighbours, so the points keep their order (and the drag its point).
            let after = index.checked_sub(1).map_or(lo, |i| points[i].0);
            let before = points.get(index + 1).map_or(hi, |p| p.0);
            let mut moved = points.to_vec();
            moved[index] = (value_of(pos.x).clamp(after, before), db_of(pos.y));
            edited = Some(CurveEdit {
                points: moved,
                continues: !point.drag_started(),
            });
        }
        if point.secondary_clicked() && points.len() > 1 {
            remove = Some(index);
        }
    }
    if let Some(index) = remove {
        let mut fewer = points.to_vec();
        fewer.remove(index);
        edited = Some(CurveEdit {
            points: fewer,
            continues: false,
        });
    }
    if response.double_clicked()
        && let Some(pos) = response.interact_pointer_pos()
    {
        let mut more = points.to_vec();
        more.push((value_of(pos.x), db_of(pos.y)));
        edited = Some(CurveEdit {
            points: more,
            continues: false,
        });
    }
    response.on_hover_text("Volume (up) by parameter value (across). Double-click to add a point.");
    edited
}
