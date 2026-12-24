//! Marks below names that were defined although they already had a meaning.

use eframe::egui::{self, Color32, Pos2, Stroke, Vec2};
use mathcrab_render::{TextShaper, TextStyle};

use super::{MathcrabApp, Palette, RegionDisplay, RegionDisplayKind, doc_rect_to_screen};
use crate::document_regions;
use crate::redefinition::Redefinition;
use crate::render_bridge::{DrawOp, Rect};

impl MathcrabApp {
    /// What the name defined in `region` meant before, if that is marked.
    /// A block that is being typed in has not decided on its name yet.
    pub(super) fn marked_redefinition(&self, region: &RegionDisplay) -> Option<Redefinition> {
        let RegionDisplayKind::Math {
            parse_error: None,
            editing: false,
            ..
        } = &region.kind
        else {
            return None;
        };
        self.sheet
            .redefinitions
            .get(&region.id)
            .copied()
            .filter(|&kind| self.preferences.redefinition_warnings.shows(kind))
    }

    /// The warning about `region` in words.
    pub(super) fn redefinition_message(&self, region: &RegionDisplay) -> Option<String> {
        let kind = self.marked_redefinition(region)?;
        let document = document_regions::find_region(&self.document.worksheet, region.id)?;
        let mathcrab_document::RegionKind::Math(statement) = &document.kind else {
            return None;
        };
        Some(kind.message(statement.defined_name()?))
    }

    /// Wavy line below the name that `ops` define.
    pub(super) fn paint_redefinition_mark(
        &self,
        painter: &egui::Painter,
        canvas_min: Pos2,
        ops: &[DrawOp],
        shaper: &dyn TextShaper,
        palette: Palette,
    ) {
        if let Some(name) = defined_name_rect(ops, shaper) {
            let rect = doc_rect_to_screen(&self.model.view, name, canvas_min);
            wavy_line(painter, rect, self.model.view.zoom(), palette.stale);
        }
    }
}

/// Tell what is marked in the block under the pointer, once it rests there.
pub(super) fn show_redefinition_hint(ui: &egui::Ui, region: egui::Rect, id: u64, message: &str) {
    let rested = ui.input(|input| input.pointer.time_since_last_movement());
    let delay = ui.style().interaction.tooltip_delay;
    if rested < delay {
        let wait = std::time::Duration::from_secs_f32(delay - rested);
        ui.ctx().request_repaint_after(wait);
        return;
    }
    egui::Tooltip::always_open(
        ui.ctx().clone(),
        ui.layer_id(),
        egui::Id::unique(("redefinition-hint", id)),
        egui::PopupAnchor::ParentRect(region),
    )
    .show(|ui| ui.label(message));
}

/// The place of everything left of `:=`, `≡` or the parameters. The bottom is
/// the baseline.
fn defined_name_rect(ops: &[DrawOp], shaper: &dyn TextShaper) -> Option<Rect> {
    let mut found: Option<(f32, f32, f32, f32)> = None;
    for op in ops {
        let DrawOp::TextRun {
            origin,
            baseline,
            text,
            font_size,
            italic,
            bold,
            ..
        } = op
        else {
            break;
        };
        let shown = text.trim();
        if shown.is_empty() {
            continue;
        }
        if shown.starts_with([':', '≔', '≡', '(']) {
            break;
        }
        let style = TextStyle {
            italic: *italic,
            bold: *bold,
        };
        let right = origin.x + shaper.measure(text, *font_size, style).width.0;
        let (left, top, end, bottom) = found.unwrap_or((origin.x, origin.y, right, *baseline));
        found = Some((
            left.min(origin.x),
            top.min(origin.y),
            end.max(right),
            bottom.max(*baseline),
        ));
    }
    let (left, top, right, bottom) = found?;
    Some(Rect {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    })
}

fn wavy_line(painter: &egui::Painter, name: egui::Rect, zoom: f32, color: Color32) {
    let step = 1.8 * zoom;
    let height = 0.8 * zoom;
    let y = name.bottom() + 3.2 * zoom;
    let count = (name.width() / step).ceil().max(3.0) as usize;
    let points = (0..=count)
        .map(|index| {
            let side = if index % 2 == 0 { height } else { -height };
            Pos2::new(name.left(), y) + Vec2::new(index as f32 * step, side)
        })
        .collect();
    painter.add(egui::Shape::line(
        points,
        Stroke::new((0.8 * zoom).max(1.0), color),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_bridge::Point;
    use mathcrab_render::DeterministicShaper;

    fn run(x: f32, text: &str) -> DrawOp {
        DrawOp::TextRun {
            origin: Point { x, y: 0.0 },
            baseline: 8.0,
            text: text.to_string(),
            font_size: 10.0,
            italic: false,
            bold: false,
            label: None,
            muted: false,
            rotation_deg: 0.0,
            source: None,
        }
    }

    #[test]
    fn the_mark_covers_the_name_and_nothing_else() {
        let shaper = DeterministicShaper::default();
        for next in [":=", "≡", "("] {
            let ops = [run(4.0, "load"), run(40.0, next), run(60.0, "5")];
            let rect = defined_name_rect(&ops, &shaper).unwrap();
            assert_eq!((rect.x, rect.width), (4.0, 24.0), "{next}");
            assert_eq!(rect.y + rect.height, 8.0);
        }
        assert!(defined_name_rect(&[], &shaper).is_none());
    }
}
