//! A small graph for editing a volume curve: parameter value across, gain in decibels up.

use opentone_runtime::VolumeCurve;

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
    let size = egui::vec2(ui.available_width().max(120.0), HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let plot = Plot::new(rect, range);
    let painter = ui.painter_at(rect);
    draw_grid(ui, &painter, &plot, rect);
    draw_curve(ui, &painter, &plot, points, now, rect);
    let mut edited = point_handles(ui, &painter, &plot, points, response.id);
    if response.double_clicked()
        && let Some(pos) = response.interact_pointer_pos()
    {
        let mut more = points.to_vec();
        more.push((plot.value_of(pos.x), plot.db_of(pos.y)));
        edited = Some(CurveEdit {
            points: more,
            continues: false,
        });
    }
    response.on_hover_text("Volume (up) by parameter value (across). Double-click to add a point.");
    edited
}

/// Where the graph plots: parameter values `lo` to `hi` across `rect`, gains from silence
/// at its bottom edge up to [`TOP_DB`].
struct Plot {
    rect: egui::Rect,
    lo: f32,
    hi: f32,
}

impl Plot {
    /// The plot inside `outer` (inset so handles at its edges fit) over `range` (a range of
    /// no width is taken to be one unit wide).
    fn new(outer: egui::Rect, range: (f32, f32)) -> Self {
        let (lo, hi) = if range.1 > range.0 {
            range
        } else {
            (range.0, range.0 + 1.0)
        };
        let rect = outer.shrink2(egui::vec2(POINT_RADIUS + 1.0, POINT_RADIUS + 1.0));
        Self { rect, lo, hi }
    }

    fn x_of(&self, value: f32) -> f32 {
        self.rect.left() + (value - self.lo) / (self.hi - self.lo) * self.rect.width()
    }

    /// The parameter value at `x`, kept in range.
    fn value_of(&self, x: f32) -> f32 {
        let value = self.lo + (x - self.rect.left()) / self.rect.width() * (self.hi - self.lo);
        value.clamp(self.lo, self.hi)
    }

    /// Where gain `db` is drawn; silence (and anything under [`BOTTOM_DB`]) on the bottom
    /// edge.
    fn y_of(&self, db: f32) -> f32 {
        let db = if db == f32::NEG_INFINITY {
            BOTTOM_DB
        } else {
            db.clamp(BOTTOM_DB, TOP_DB)
        };
        self.rect.bottom() - (db - BOTTOM_DB) / (TOP_DB - BOTTOM_DB) * self.rect.height()
    }

    /// The gain at `y`, in tenths of a decibel: silence within half a decibel of the bottom
    /// edge, or below it.
    fn db_of(&self, y: f32) -> f32 {
        let db = BOTTOM_DB + (self.rect.bottom() - y) / self.rect.height() * (TOP_DB - BOTTOM_DB);
        if db <= BOTTOM_DB + 0.5 {
            f32::NEG_INFINITY
        } else {
            (db.min(TOP_DB) * 10.0).round() / 10.0
        }
    }
}

/// The background, and a labelled line at each of [`GRID_DB`] and at silence.
fn draw_grid(ui: &egui::Ui, painter: &egui::Painter, plot: &Plot, rect: egui::Rect) {
    let visuals = ui.visuals();
    painter.rect_filled(rect, 3.0, visuals.extreme_bg_color);
    let grid = egui::Stroke::new(1.0, visuals.faint_bg_color);
    let font = egui::FontId::proportional(10.0);
    let (left, right) = (plot.rect.left(), plot.rect.right());
    for db in GRID_DB {
        let y = plot.y_of(db);
        painter.line_segment([egui::pos2(left, y), egui::pos2(right, y)], grid);
        painter.text(
            egui::pos2(right, y),
            egui::Align2::RIGHT_BOTTOM,
            format!("{db} dB"),
            font.clone(),
            visuals.weak_text_color(),
        );
    }
    painter.text(
        egui::pos2(right, plot.rect.bottom()),
        egui::Align2::RIGHT_BOTTOM,
        "silent",
        font,
        visuals.weak_text_color(),
    );
}

/// The curve as the engine computes it (one segment per pixel column), and a line at
/// `now`.
fn draw_curve(
    ui: &egui::Ui,
    painter: &egui::Painter,
    plot: &Plot,
    points: &[(f32, f32)],
    now: Option<f32>,
    rect: egui::Rect,
) {
    let visuals = ui.visuals();
    let curve = VolumeCurve::new("", points.iter().copied());
    let line: Vec<egui::Pos2> = (0..=plot.rect.width().ceil() as usize)
        .map(|i| {
            let x = plot.rect.left() + i as f32;
            let gain = curve.gain(plot.value_of(x));
            let db = if gain > 0.0 {
                20.0 * gain.log10()
            } else {
                f32::NEG_INFINITY
            };
            egui::pos2(x, plot.y_of(db))
        })
        .collect();
    painter.add(egui::Shape::line(
        line,
        egui::Stroke::new(1.5, crate::ui::theme::for_ui(ui).curve),
    ));
    if let Some(now) = now {
        let x = plot.x_of(now.clamp(plot.lo, plot.hi));
        painter.line_segment(
            [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
            egui::Stroke::new(1.0, visuals.warn_fg_color),
        );
    }
}

/// Each point's handle: dragged, it moves (between its neighbours, so the points keep
/// their order and the drag keeps its point); right-clicked, it goes (one always stays).
fn point_handles(
    ui: &egui::Ui,
    painter: &egui::Painter,
    plot: &Plot,
    points: &[(f32, f32)],
    id: egui::Id,
) -> Option<CurveEdit> {
    let visuals = ui.visuals();
    let hot = crate::ui::theme::for_ui(ui).curve;
    let mut edited = None;
    let mut remove = None;
    for (index, &(value, db)) in points.iter().enumerate() {
        let center = egui::pos2(plot.x_of(value.clamp(plot.lo, plot.hi)), plot.y_of(db));
        let handle = egui::Rect::from_center_size(center, egui::Vec2::splat(GRAB_RADIUS * 2.0));
        let gain = if db == f32::NEG_INFINITY {
            "silent".to_string()
        } else {
            format!("{db:+.1} dB")
        };
        let point = ui
            .interact(
                handle,
                id.with(("point", index)),
                egui::Sense::click_and_drag(),
            )
            .on_hover_text(format!(
                "{value:.3}: {gain}. Drag to move, right-click to remove"
            ));
        let color = if point.hovered() || point.dragged() {
            hot
        } else {
            visuals.widgets.inactive.fg_stroke.color
        };
        painter.circle(center, POINT_RADIUS, color, egui::Stroke::NONE);
        if point.dragged()
            && let Some(pos) = point.interact_pointer_pos()
        {
            let (after, before) = drag_bounds(plot, points, index);
            let mut moved = points.to_vec();
            moved[index] = (plot.value_of(pos.x).clamp(after, before), plot.db_of(pos.y));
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
    edited
}

/// Where point `index` may be dragged: between its neighbours (the plot's ends for the
/// first and last), as a range `clamp` takes. Points a file holds may be out of order, past
/// the plot's ends or not numbers: the neighbours are kept on the plot (`max` and `min` pass
/// over a NaN) and taken lower first.
fn drag_bounds(plot: &Plot, points: &[(f32, f32)], index: usize) -> (f32, f32) {
    let on_plot = |value: f32| value.max(plot.lo).min(plot.hi);
    let after = index
        .checked_sub(1)
        .map_or(plot.lo, |i| on_plot(points[i].0));
    let before = points.get(index + 1).map_or(plot.hi, |p| on_plot(p.0));
    (after.min(before), after.max(before))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plot() -> Plot {
        // Inset, 100 px across 0..1 and 132 px from silence (-60 dB) up to +6 dB.
        let outer = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(110.0, 142.0));
        Plot::new(outer, (0.0, 1.0))
    }

    #[test]
    fn gains_map_to_heights_and_back_with_silence_at_the_bottom() {
        let plot = plot();
        assert_eq!(plot.y_of(f32::NEG_INFINITY), plot.rect.bottom());
        assert_eq!(
            plot.y_of(-90.0),
            plot.rect.bottom(),
            "below the graph: at its edge"
        );
        assert_eq!(plot.db_of(plot.rect.bottom()), f32::NEG_INFINITY);
        assert_eq!(plot.db_of(plot.rect.bottom() + 10.0), f32::NEG_INFINITY);
        assert_eq!(plot.db_of(plot.y_of(-6.0)), -6.0);
        assert_eq!(
            plot.db_of(plot.y_of(TOP_DB) - 20.0),
            TOP_DB,
            "above the top: the top"
        );
        assert_eq!(plot.value_of(plot.x_of(0.25)), 0.25);
        assert_eq!(plot.value_of(-50.0), 0.0, "kept in range");
    }

    #[test]
    fn a_range_of_no_width_is_one_unit_wide() {
        let plot = Plot::new(
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(50.0, 50.0)),
            (3.0, 3.0),
        );
        assert_eq!((plot.lo, plot.hi), (3.0, 4.0));
    }

    #[test]
    fn a_point_out_of_order_or_out_of_range_is_dragged_within_a_range() {
        let plot = plot();
        // As a file may hold them: unsorted, and past the plot's end.
        for points in [
            vec![(0.8, 0.0), (0.2, -6.0), (0.5, -3.0)],
            vec![(0.2, 0.0), (1.5, -6.0), (0.9, -3.0)],
            vec![(-0.5, 0.0), (f32::NAN, -6.0)],
        ] {
            for index in 0..points.len() {
                let (lo, hi) = drag_bounds(&plot, &points, index);
                assert!(lo <= hi, "{points:?} point {index}: {lo}..{hi}");
                let _ = 0.5f32.clamp(lo, hi);
            }
        }
    }
}
