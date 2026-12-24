//! The window for the texts of a plot: titles and the names in the legend.

use eframe::egui::{self, Color32, Sense, Stroke, Vec2};
use mathcrab_document::RegionKind;
use mathcrab_plot::{AxisSpec, Plot, PlotKind};

use super::MathcrabApp;
use super::Palette;
use super::chrome::{TOOL_FONT_SIZE, TOOL_HEIGHT, ui_font};
use super::dialogs::{dialog, dialog_buttons, dialog_field, dialog_heading};
use super::menus::select_all;

const WIDTH: f32 = 400.0;
const LABEL_WIDTH: f32 = 110.0;
const ROW_GAP: f32 = 6.0;
/// The names of more traces than this scroll.
const VISIBLE_TRACES: f32 = 6.0;

/// Texts of a plot while they are edited.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct PlotTitles {
    region: u64,
    kind: PlotKind,
    title: String,
    axes: Vec<(&'static str, String)>,
    traces: Vec<TraceName>,
}

#[derive(Debug, Clone, PartialEq)]
struct TraceName {
    name: String,
    /// What the legend says without a name.
    expression: String,
    color: Color32,
}

fn axis_texts(plot: &mut Plot) -> Vec<(&'static str, &mut Option<String>)> {
    let names = if plot.kind == PlotKind::Polar {
        ["Angle axis", "Radius axis"]
    } else {
        ["X axis", "Y axis"]
    };
    let z_axis = plot.plot3d.as_mut().map(|plot3d| &mut plot3d.z_axis);
    let axes: [(&'static str, Option<&mut AxisSpec>); 3] = [
        (names[0], plot.x_axes.first_mut()),
        (names[1], plot.y_axes.first_mut()),
        ("Z axis", z_axis.filter(|_| plot.kind == PlotKind::Plot3D)),
    ];
    axes.into_iter()
        .filter_map(|(name, axis)| Some((name, &mut axis?.label)))
        .collect()
}

/// The text without surrounding spaces, or `None` when nothing is left.
fn some_text(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

impl PlotTitles {
    fn of(region: u64, plot: &Plot) -> Self {
        let mut copy = plot.clone();
        let axes = axis_texts(&mut copy)
            .into_iter()
            .map(|(name, text)| (name, text.clone().unwrap_or_default()))
            .collect();
        let named = matches!(plot.kind, PlotKind::Xy | PlotKind::Polar);
        let traces = plot.traces.iter().filter(|_| named).map(|trace| TraceName {
            name: trace.name.clone().unwrap_or_default(),
            expression: trace
                .y_expr
                .as_ref()
                .or(trace.r_expr.as_ref())
                .cloned()
                .unwrap_or_default(),
            color: Color32::from_rgb(trace.color.r, trace.color.g, trace.color.b),
        });
        Self {
            region,
            kind: plot.kind,
            title: plot.title.clone(),
            axes,
            traces: traces.collect(),
        }
    }

    /// Write the texts into `plot`. The first name also shows the legend,
    /// because it would not be seen without it.
    fn apply(&self, plot: &mut Plot) {
        plot.title = self.title.trim().to_owned();
        for ((_, text), (_, slot)) in self.axes.iter().zip(axis_texts(plot)) {
            *slot = some_text(text);
        }
        let had_names = plot.traces.iter().any(|trace| trace.name.is_some());
        for (draft, trace) in self.traces.iter().zip(&mut plot.traces) {
            trace.name = some_text(&draft.name);
        }
        if !had_names && plot.traces.iter().any(|trace| trace.name.is_some()) {
            plot.legend.visible = true;
        }
    }
}

impl MathcrabApp {
    /// Open the window for the titles of the active plot.
    pub fn open_plot_titles(&mut self) {
        let Some(id) = self.active_plot_region_id() else {
            return;
        };
        self.finish_plot_field_edit();
        self.close_dialogs();
        if let Some(region) = self.document.worksheet.region(id)
            && let RegionKind::Plot(plot) = &region.kind
        {
            self.plot_titles = Some(PlotTitles::of(id, &plot.plot));
            self.dialog_focus_pending = true;
        }
    }

    fn apply_plot_titles(&mut self, titles: &PlotTitles) {
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        if let Some(region) = self.document.worksheet.region_mut(titles.region)
            && let RegionKind::Plot(plot) = &mut region.kind
        {
            titles.apply(&mut plot.plot);
        }
        self.finish_structural("edit plot titles", before);
    }

    pub(super) fn show_plot_titles(&mut self, ctx: &egui::Context) {
        let Some(mut titles) = self.plot_titles.clone() else {
            return;
        };
        let focus = std::mem::take(&mut self.dialog_focus_pending);
        let (apply, cancel) = dialog(ctx, "plot-titles", "Titles", WIDTH, |ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(ROW_GAP);
            let field = text_row(ui, "Plot", None, &mut titles.title, "");
            if focus {
                field.request_focus();
            }
            for (name, text) in &mut titles.axes {
                text_row(ui, name, None, text, "");
            }
            if !titles.traces.is_empty() {
                ui.add_space(6.0);
                dialog_heading(ui, "Names in the legend");
                let height = VISIBLE_TRACES * (TOOL_HEIGHT + ROW_GAP);
                egui::ScrollArea::vertical()
                    .max_height(height)
                    .show(ui, |ui| {
                        for (index, trace) in titles.traces.iter_mut().enumerate() {
                            let label = format!("Trace {}", index + 1);
                            let color = Some(trace.color);
                            text_row(ui, &label, color, &mut trace.name, &trace.expression);
                        }
                    });
            }
            let enter = ui.input(|input| input.key_pressed(egui::Key::Enter));
            let (apply, cancel) = dialog_buttons(ui, "Apply", "Ctrl+Z undoes it", |_| {});
            (apply || enter, cancel)
        });
        if apply {
            self.apply_plot_titles(&titles);
        }
        if apply || cancel {
            self.close_dialogs();
        } else {
            self.plot_titles = Some(titles);
        }
    }
}

/// A label, for a trace with a sample of its color, and a text field.
fn text_row(
    ui: &mut egui::Ui,
    label: &str,
    color: Option<Color32>,
    text: &mut String,
    hint: &str,
) -> egui::Response {
    let palette = Palette::for_theme(ui.visuals().dark_mode);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let size = Vec2::new(LABEL_WIDTH, TOOL_HEIGHT);
        let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, label));
        let field = dialog_field(ui, text, hint, ui.available_width());
        // Coming from another field, typing replaces the old text.
        if field.gained_focus() && !ui.input(|input| input.pointer.any_down()) {
            select_all(ui, field.id, text);
        }
        // The field may be taller than the row.
        let mut start = egui::pos2(rect.left(), field.rect.center().y);
        if let Some(color) = color {
            let end = start + Vec2::new(16.0, 0.0);
            ui.painter()
                .line_segment([start, end], Stroke::new(2.5, color));
            start.x += 24.0;
        }
        ui.painter().text(
            start,
            egui::Align2::LEFT_CENTER,
            label,
            ui_font(TOOL_FONT_SIZE),
            palette.chrome_ink,
        );
        field.labelled_by(response.id)
    })
    .inner
}

#[cfg(test)]
mod tests {
    use mathcrab_plot::TraceSpec;

    use super::*;

    #[test]
    fn titles_and_names_are_written_and_removed() {
        let mut plot = Plot::xy();
        plot.add_trace(TraceSpec::function("sin(x)"));
        let mut titles = PlotTitles::of(1, &plot);
        assert_eq!(titles.traces[0].expression, "sin(x)");
        titles.title = " Load ".into();
        titles.axes[1].1 = "Force".into();
        titles.traces[0].name = "Beam".into();
        titles.apply(&mut plot);
        assert_eq!(plot.title, "Load");
        assert_eq!(plot.y_axes[0].label.as_deref(), Some("Force"));
        assert_eq!(plot.x_axes[0].label, None);
        assert_eq!(plot.traces[0].name.as_deref(), Some("Beam"));
        assert!(plot.legend.visible, "a name is only seen in the legend");

        plot.legend.visible = false;
        let mut titles = PlotTitles::of(1, &plot);
        titles.title.clear();
        titles.apply(&mut plot);
        assert_eq!(plot.title, "");
        assert!(!plot.legend.visible, "the legend stays as it was chosen");
    }

    #[test]
    fn only_3d_plots_have_a_third_axis() {
        let names = |plot: &Plot| -> Vec<&str> {
            let titles = PlotTitles::of(1, plot);
            titles.axes.iter().map(|(name, _)| *name).collect()
        };
        assert_eq!(names(&Plot::xy()), ["X axis", "Y axis"]);
        assert_eq!(names(&Plot::polar()), ["Angle axis", "Radius axis"]);
        assert_eq!(names(&Plot::plot3d()), ["X axis", "Y axis", "Z axis"]);
    }
}
