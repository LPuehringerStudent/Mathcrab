//! One-time confirmation dialog for saving directly back to a `.mcdx` file.

use eframe::egui;

use super::chrome::Tool;
use super::dialogs::{dialog, dialog_note};

/// State of the `.mcdx` save-confirmation modal.
#[derive(Debug, Clone)]
pub(super) struct McdxSaveDialog {
    /// Conversion warnings or Mathcrab-only state that saving to `.mcdx`
    /// could drop or approximate.
    pub(super) reason: String,
}

impl super::MathcrabApp {
    pub(super) fn show_mcdx_save_dialog(&mut self, ctx: &egui::Context) {
        let Some(state) = self.mcdx_save_dialog.clone() else {
            return;
        };
        let mut save_anyway = false;
        let mut save_as_mcrab = false;
        let mut cancel = false;
        dialog(
            ctx,
            "mcdx-save-confirm",
            "Save changes to .mcdx?",
            480.0,
            |ui| {
                dialog_note(
                    ui,
                    "This worksheet was opened from a Mathcad .mcdx file. Saving directly back to \
                 .mcdx can drop or approximate some imported content:",
                );
                ui.add_space(6.0);
                dialog_note(ui, &state.reason);
                ui.add_space(6.0);
                dialog_note(
                    ui,
                    "You can save back to .mcdx anyway, save a native .mcrab copy instead, or cancel.",
                );
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(Tool::text("Save as .mcrab...").dialog())
                        .on_hover_text("Save a native Mathcrab copy and switch to it")
                        .clicked()
                    {
                        save_as_mcrab = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if ui
                            .add(
                                Tool::text("Save to .mcdx anyway")
                                    .primary()
                                    .dialog()
                                    .min_width(140.0),
                            )
                            .on_hover_text("Save the edits directly back to the .mcdx file")
                            .clicked()
                        {
                            save_anyway = true;
                        }
                        if ui
                            .add(Tool::text("Cancel").dialog().min_width(92.0))
                            .on_hover_text("Keep editing without saving (Esc)")
                            .clicked()
                        {
                            cancel = true;
                        }
                    });
                });
            },
        );
        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            cancel = true;
        }
        if save_anyway {
            self.confirm_mcdx_save_anyway();
        } else if save_as_mcrab {
            self.save_as_mcrab_with_dialog();
        } else if cancel {
            self.cancel_mcdx_save_warning();
        }
    }
}
