//! Marks unknown words in text blocks, and what can be done about them: the
//! suggestions in the right-click menu, the Spelling menu of the Text tab, and
//! the window with the user's own words.

use std::borrow::Cow;

use super::chrome::{MenuRow, Tool, tool_menu};
use super::dialogs::{
    dialog, dialog_close, dialog_field, dialog_heading, dialog_list, dialog_note,
};
use super::menus::menu_heading;
use super::ribbon::RibbonOutput;
use super::*;
use crate::rich_text_editor::paragraph_flat_text;
use crate::spelling::{Language, SpellChecker, language_of, stored_word};

/// Color of the line under unknown words, readable on light and dark blocks.
const WAVE: Color32 = Color32::from_rgb(0xE5, 0x3E, 0x3E);

/// Text that is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TextPlace {
    /// A text block of the worksheet.
    Block(u64),
    /// An item of a header or footer, on a page that shows it.
    Band {
        band: HeaderFooterBand,
        first_page: bool,
        page: usize,
        item: usize,
    },
}

/// An unknown word in a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Misspelling {
    place: TextPlace,
    paragraph: usize,
    range: std::ops::Range<usize>,
    pub(super) word: String,
    pub(super) suggestions: Vec<String>,
}

impl Misspelling {
    fn start(&self) -> RichTextPosition {
        RichTextPosition::new(self.paragraph, self.range.start)
    }

    fn end(&self) -> RichTextPosition {
        RichTextPosition::new(self.paragraph, self.range.end)
    }
}

/// Spell check of the worksheet, as the Ribbon shows it.
#[derive(Debug, Clone)]
pub(super) struct SpellingView {
    enabled: bool,
    language: Option<Language>,
    /// Language of the worksheet that has no word list.
    unknown: Option<String>,
}

/// The window with the user's words.
#[derive(Debug, Clone, Default)]
pub(super) struct DictionaryDialog {
    word: String,
    focus: bool,
}

/// The Spelling menu of the Text tab.
pub(super) fn spelling_menu(ui: &mut egui::Ui, view: &SpellingView, out: &mut RibbonOutput) {
    let tool = Tool::new(Icon::Spelling, "Spelling")
        .selected(view.enabled)
        .large();
    let hint = "Check the text of this worksheet for spelling mistakes";
    tool_menu(ui, tool, hint, |ui| {
        ui.set_min_width(220.0);
        ui.spacing_mut().item_spacing.y = 1.0;
        let mut row = |ui: &mut egui::Ui, row: MenuRow<'_>, action: RibbonAction| {
            if ui.add(row).clicked() {
                out.actions.push(action);
                ui.close();
            }
        };
        row(
            ui,
            MenuRow::choice("Check spelling", view.enabled),
            RibbonAction::ToggleSpellCheck,
        );
        ui.separator();
        menu_heading(ui, "Language");
        for language in Language::ALL {
            let current = view.language == Some(language);
            row(
                ui,
                MenuRow::choice(language.name(), current),
                RibbonAction::SetProofingLanguage(language),
            );
        }
        if let Some(tag) = &view.unknown {
            let label = format!("{tag} (no word list)");
            ui.add(MenuRow::choice(&label, true).enabled(false));
        }
        ui.separator();
        let next = RibbonAction::NextMisspelling;
        let keys = shortcuts::keys_for(&next);
        let find = MenuRow::new(Some(Icon::Find), "Next mistake", keys).enabled(view.enabled);
        row(ui, find, next);
        row(
            ui,
            MenuRow::new(Some(Icon::Preferences), "My dictionary…", ""),
            RibbonAction::OpenDictionary,
        );
    });
}

/// Draw a wave from `left` to `right`.
fn paint_wave(painter: &egui::Painter, left: Pos2, right: f32, zoom: f32) {
    let step = (2.0 * zoom).clamp(1.5, 4.0);
    let height = step * 0.8;
    let count = ((right - left.x) / step).ceil().max(1.0) as usize;
    let points = (0..=count).map(|index| {
        let x = (left.x + index as f32 * step).min(right);
        Pos2::new(x, left.y + if index % 2 == 0 { 0.0 } else { height })
    });
    let stroke = Stroke::new((0.9 * zoom).clamp(0.8, 2.0), WAVE);
    painter.line(points.collect(), stroke);
}

impl MathcrabApp {
    /// Language the text is checked in, `None` if it is not checked.
    fn spelling_language(&self) -> Option<Language> {
        language_of(&self.document.worksheet, self.preferences.language)
    }

    pub(super) fn spelling_view(&self) -> SpellingView {
        let settings = &self.document.worksheet.spelling;
        let tag = settings.language.as_deref();
        let language = match tag {
            Some(tag) => Language::for_tag(tag),
            None => Some(self.preferences.language),
        };
        SpellingView {
            enabled: settings.enabled,
            language,
            unknown: tag.filter(|_| language.is_none()).map(str::to_owned),
        }
    }

    /// The language to check in, once its words have been read.
    pub(super) fn ready_spelling_language(&self, ctx: &egui::Context) -> Option<Language> {
        let language = self.spelling_language()?;
        let ctx = ctx.clone();
        self.spell_checker
            .ready(language, move || ctx.request_repaint())
            .then_some(language)
    }

    fn unknown_words(
        &self,
        language: Language,
        paragraph: &mathcrab_document::Paragraph,
    ) -> Vec<std::ops::Range<usize>> {
        let ignored = &self.document.worksheet.spelling.ignored;
        self.spell_checker
            .unknown_words(language, ignored, paragraph)
    }

    /// The unknown words of a text block, each with the index of its paragraph.
    /// The word being typed is left out until it is finished.
    pub(super) fn misspellings_in(
        &self,
        ctx: &egui::Context,
        document: &RichTextDocument,
        editor: Option<&RichTextEditor>,
    ) -> Vec<(usize, std::ops::Range<usize>)> {
        let Some(language) = self.ready_spelling_language(ctx) else {
            return Vec::new();
        };
        let typed = editor
            .filter(|editor| editor.is_typing())
            .map(|editor| editor.selection().focus);
        let mut words = Vec::new();
        for (index, paragraph) in document.paragraphs.iter().enumerate() {
            let unknown = self.unknown_words(language, paragraph).into_iter();
            words.extend(
                unknown
                    .filter(|word| typed != Some(RichTextPosition::new(index, word.end)))
                    .map(|word| (index, word)),
            );
        }
        words
    }

    /// The unknown words of a header or footer item at rest. The values of
    /// fields, such as the file name, are not checked.
    pub(super) fn misspellings_in_band(
        &self,
        ctx: &egui::Context,
        paragraph: &page_presentation::ResolvedHeaderFooterParagraph,
    ) -> Vec<(usize, std::ops::Range<usize>)> {
        let document = page_presentation::resolved_paragraph_to_rich_text(paragraph);
        let mut words = self.misspellings_in(ctx, &document, None);
        if !words.is_empty() {
            let fields = page_presentation::field_ranges(paragraph);
            words.retain(|(line, word)| {
                !(fields.iter()).any(|(at, field)| {
                    at == line && word.start < field.end && field.start < word.end
                })
            });
        }
        words
    }

    /// Draw a wave under words of a block whose text starts at `origin`.
    pub(super) fn paint_misspellings(
        &self,
        painter: &egui::Painter,
        canvas_min: Pos2,
        origin: Point,
        layout: &RichTextLayout,
        words: &[(usize, std::ops::Range<usize>)],
    ) {
        let zoom = self.model.view.zoom();
        let visible = painter.clip_rect();
        let mut words = words.iter().peekable();
        for line in &layout.lines {
            // Words and lines have the same order; a word can continue on the
            // next line.
            while words
                .next_if(|(paragraph, word)| {
                    (*paragraph, word.end) <= (line.paragraph, line.flat_start)
                })
                .is_some()
            {}
            let at = |x: f32| {
                let point = Point {
                    x: origin.x + x,
                    y: origin.y + line.baseline + 0.14 * TEXT_FONT_SIZE,
                };
                doc_point_to_screen(&self.model.view, point, canvas_min)
            };
            if !visible.y_range().contains(at(0.0).y) {
                continue;
            }
            for (_, word) in (words.clone()).take_while(|(paragraph, word)| {
                *paragraph == line.paragraph && word.start < line.flat_end
            }) {
                if let Some((left, right)) = line.span(word) {
                    paint_wave(painter, at(left), at(right).x, zoom);
                }
            }
        }
    }

    /// The unknown word at a point of the worksheet, with suggestions.
    pub(super) fn misspelling_at(
        &self,
        doc_point: Point,
        painter: &egui::Painter,
    ) -> Option<Misspelling> {
        let language = self.ready_spelling_language(painter.ctx())?;
        let (region_id, paragraph, range) = self.with_text_at(
            doc_point,
            painter,
            |_| true,
            |region_id, document, layout, point| {
                let line = (layout.lines.iter())
                    .find(|line| (line.top..=line.top + line.height).contains(&point.y))?;
                let paragraph = document.paragraphs.get(line.paragraph)?;
                let range =
                    (self.unknown_words(language, paragraph).into_iter()).find(|range| {
                        line.span(range)
                            .is_some_and(|(left, right)| (left..=right).contains(&point.x))
                    })?;
                Some((region_id, line.paragraph, range))
            },
        )?;
        self.misspelling(language, TextPlace::Block(region_id), paragraph, range)
    }

    /// The unknown word at a point of the header or footer item being edited.
    pub(super) fn band_misspelling_at(&self, point: Point, ui: &egui::Ui) -> Option<Misspelling> {
        let language = self.ready_spelling_language(ui.ctx())?;
        let (origin, layout) = self.header_footer_edit_layout(ui)?;
        let (place, document) = self.edited_band_text()?;
        let (x, y) = (point.x - origin.x, point.y - origin.y);
        let line =
            (layout.lines.iter()).find(|line| (line.top..=line.top + line.height).contains(&y))?;
        let paragraph = document.paragraphs.get(line.paragraph)?;
        let range = (self.unknown_words(language, paragraph).into_iter()).find(|range| {
            line.span(range)
                .is_some_and(|(left, right)| (left..=right).contains(&x))
        })?;
        self.misspelling(language, place, line.paragraph, range)
    }

    fn misspelling(
        &self,
        language: Language,
        place: TextPlace,
        paragraph: usize,
        range: std::ops::Range<usize>,
    ) -> Option<Misspelling> {
        let document = match place {
            TextPlace::Block(region_id) => self.shown_text(region_id)?,
            TextPlace::Band { .. } => self.edited_band_text()?.1,
        };
        let text = paragraph_flat_text(document.paragraphs.get(paragraph)?);
        let word = text.get(range.clone())?.to_owned();
        Some(Misspelling {
            place,
            paragraph,
            range,
            suggestions: self.spell_checker.suggestions(language, &word),
            word,
        })
    }

    /// The text of a block as it is on the page.
    fn shown_text(&self, region_id: u64) -> Option<&RichTextDocument> {
        let region = (self.sheet.regions.iter()).find(|region| region.id == region_id)?;
        match &region.kind {
            RegionDisplayKind::RichText { document, .. } => Some(document),
            _ => None,
        }
    }

    /// Replace the word with one of its suggestions.
    pub(super) fn correct_spelling(&mut self, mistake: &Misspelling, suggestion: &str) -> bool {
        const LABEL: &str = "correct spelling";
        let (start, end) = (mistake.start(), mistake.end());
        self.edit_text(mistake.place)
            && match mistake.place {
                TextPlace::Block(_) => self
                    .apply_rich_edit(LABEL, |editor| editor.replace_range(start, end, suggestion)),
                TextPlace::Band { .. } => self.edit_header_footer_item(LABEL, |editor| {
                    editor.rich_mut().replace_range(start, end, suggestion)
                }),
            }
    }

    /// Open the text for typing.
    fn edit_text(&mut self, place: TextPlace) -> bool {
        match place {
            TextPlace::Block(region_id) => {
                (self.header_footer_editor.is_none() || self.close_header_footer_edit())
                    && self.edit_text_block(region_id)
            }
            TextPlace::Band {
                band,
                first_page,
                page,
                item,
            } => self.edit_header_footer_text(band, first_page, page, item),
        }
    }

    fn edit_text_block(&mut self, region_id: u64) -> bool {
        if self.editor.active_region() == Some(region_id) {
            self.commit_active_embedded_edit();
            return true;
        }
        self.finish_editing();
        self.model.set_selection(Some(region_id));
        self.start_editing_region(region_id)
    }

    /// Count the word as right in this worksheet.
    pub(super) fn ignore_misspelling(&mut self) {
        if let Some(mistake) = self.menu_misspelling.take() {
            let word = stored_word(&mistake.word);
            if mathcrab_document::SpellingSettings::is_ignorable(&word) {
                self.change_spelling(|settings| settings.ignored.insert(word));
            }
        }
    }

    /// Add the word to the user's dictionary.
    pub(super) fn add_misspelling_to_dictionary(&mut self) {
        if let Some(mistake) = self.menu_misspelling.take() {
            let added = self.spell_checker.add(&mistake.word);
            self.report_dictionary(added);
        }
    }

    fn report_dictionary(&mut self, saved: std::io::Result<()>) {
        if let Err(error) = saved {
            self.status_error = Some(format!("Cannot save the dictionary: {error}"));
        }
    }

    /// Change the settings without leaving the text being edited.
    fn change_spelling(
        &mut self,
        change: impl FnOnce(&mut mathcrab_document::SpellingSettings) -> bool,
    ) {
        if change(&mut self.document.worksheet.spelling) {
            self.document.mark_dirty();
        }
    }

    /// Switch the spell check of the worksheet on or off.
    pub(super) fn toggle_spell_check(&mut self) {
        self.change_spelling(|settings| {
            settings.enabled = !settings.enabled;
            true
        });
    }

    /// Check the worksheet, and new ones, in `language`.
    pub(super) fn set_proofing_language(&mut self, language: Language) {
        self.change_spelling(|settings| {
            settings.enabled = true;
            settings.language = Some(language.tag().to_owned());
            true
        });
        if self.preferences.language != language {
            self.preferences.language = language;
            self.persist_preferences();
        }
    }

    /// Select the next unknown word in reading order and show what can be done
    /// about it. After the last one it starts at the top again.
    pub(super) fn go_to_next_misspelling(&mut self) {
        let Some(language) = self.spelling_language() else {
            self.status_notice = Some("Spell check is off for this worksheet".to_owned());
            return;
        };
        language.load();
        let mut blocks: Vec<_> = (self.sheet.regions.iter())
            .filter_map(|region| match &region.kind {
                RegionDisplayKind::RichText { document, .. } => Some((region, document)),
                _ => None,
            })
            .collect();
        blocks.sort_by(|(a, _), (b, _)| {
            (a.page.cmp(&b.page))
                .then(a.pos.y.total_cmp(&b.pos.y))
                .then(a.pos.x.total_cmp(&b.pos.x))
        });
        let mut texts: Vec<(TextPlace, Cow<'_, RichTextDocument>)> = (blocks.iter())
            .map(|(region, document)| (TextPlace::Block(region.id), Cow::Borrowed(*document)))
            .collect();
        texts.extend(
            (self.header_footer_texts().into_iter())
                .map(|(place, document)| (place, Cow::Owned(document))),
        );
        let mut all = Vec::new();
        for (index, (place, document)) in texts.iter().enumerate() {
            for (paragraph, content) in document.paragraphs.iter().enumerate() {
                for range in self.unknown_words(language, content) {
                    let start = RichTextPosition::new(paragraph, range.start);
                    all.push(((index, start), *place, range));
                }
            }
        }
        // Go on behind the cursor, or from the selected block.
        let (current, caret) = if self.header_footer_editor.is_some() {
            let place = self.edited_band_text().map(|(place, _)| place);
            let mode = self.header_footer_editor.as_ref();
            let edit = mode.and_then(|mode| mode.edit.as_ref());
            (place, edit.map(|edit| edit.editor.rich().selection().end()))
        } else {
            let active = self.editor.active_region();
            let editor = self.editor.active_rich_text_editor();
            (
                (active.or(self.model.selected_region)).map(TextPlace::Block),
                editor
                    .filter(|_| active.is_some())
                    .map(|editor| editor.selection().end()),
            )
        };
        let from = texts
            .iter()
            .position(|(place, _)| Some(*place) == current)
            .map(|index| (index, caret.unwrap_or_default()));
        let next = (all.iter())
            .find(|(at, ..)| from.is_none_or(|from| *at >= from))
            .or(all.first());
        let Some(((_, start), place, range)) = next.cloned() else {
            self.status_notice = Some("No spelling mistakes found".to_owned());
            return;
        };
        if !self.edit_text(place) {
            return;
        }
        if let TextPlace::Block(region_id) = place {
            self.scroll_region_into_view(region_id);
        }
        let mistake = self.misspelling(language, place, start.paragraph, range);
        if let Some(mistake) = mistake {
            let editor = match place {
                TextPlace::Block(_) => self.editor.active_rich_text_editor_mut(),
                TextPlace::Band { .. } => (self.header_footer_editor.as_mut())
                    .and_then(|mode| mode.edit.as_mut())
                    .map(|edit| edit.editor.rich_mut()),
            };
            if let Some(editor) = editor {
                editor.set_selection(mistake.start(), mistake.end());
            }
            self.next_misspelling = Some(mistake);
        }
    }

    /// Open the menu below the word [`Self::go_to_next_misspelling`] found,
    /// now that its place is known.
    pub(super) fn show_next_misspelling(&mut self, ui: &egui::Ui, canvas_rect: egui::Rect) {
        let Some(mistake) = self.next_misspelling.take() else {
            return;
        };
        let below = |origin: Point, layout: &RichTextLayout| {
            let (line, (left, _)) = (layout.lines.iter())
                .filter(|line| line.paragraph == mistake.paragraph)
                .find_map(|line| Some((line, line.span(&mistake.range)?)))?;
            Some(Point {
                x: origin.x + left,
                y: origin.y + line.top + line.height + 2.0,
            })
        };
        let below = match mistake.place {
            TextPlace::Block(region_id) => (self.active_rich_geometry.as_ref())
                .filter(|place| place.region_id == region_id)
                .and_then(|place| below(place.content_origin, &place.layout)),
            TextPlace::Band { .. } => (self.header_footer_edit_layout(ui))
                .and_then(|(origin, layout)| below(origin, &layout)),
        };
        let Some(below) = below else {
            return;
        };
        let screen = doc_point_to_screen(&self.model.view, below, canvas_rect.min);
        let position = screen.clamp(canvas_rect.min, canvas_rect.max);
        self.menu_link = None;
        self.menu_misspelling = Some(mistake);
        self.open_context_menu(position, crate::context_menu::ContextTarget::Content, None);
    }

    pub(super) fn open_dictionary(&mut self) {
        self.dictionary_dialog = Some(DictionaryDialog {
            focus: true,
            ..Default::default()
        });
    }

    pub(super) fn show_dictionary_dialog(&mut self, ctx: &egui::Context) {
        const WIDTH: f32 = 380.0;
        const OWN_HEIGHT: f32 = 170.0;
        const IGNORED_HEIGHT: f32 = 90.0;
        let Some(mut state) = self.dictionary_dialog.take() else {
            return;
        };
        let own: Vec<String> = self.spell_checker.own_words().map(str::to_owned).collect();
        let ignored: Vec<String> = (self.document.worksheet.spelling.ignored.iter())
            .cloned()
            .collect();
        let (mut remove, mut unignore, mut submitted) = (None, None, false);
        let palette = Palette::for_theme(ctx.global_style().visuals.dark_mode);
        let cancel = dialog(ctx, "dictionary", "My dictionary", WIDTH, |ui| {
            dialog_heading(ui, "Your words");
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let field = dialog_field(ui, &mut state.word, "New word", WIDTH - 84.0);
                if std::mem::take(&mut state.focus) {
                    field.request_focus();
                }
                let enter = ui.input(|input| input.key_pressed(egui::Key::Enter));
                let add = Tool::text("Add").dialog().min_width(76.0);
                let can_add = !state.word.trim().is_empty();
                submitted = ui.add_enabled(can_add, add).clicked()
                    || can_add && field.lost_focus() && enter;
            });
            ui.add_space(6.0);
            let words =
                |ui: &mut egui::Ui, words: &[String], height, chosen: &mut Option<String>| {
                    dialog_list(ui, WIDTH, height, |ui| {
                        for word in words {
                            if word_row(ui, word, &palette) {
                                *chosen = Some(word.clone());
                            }
                        }
                    });
                };
            if own.is_empty() {
                dialog_note(
                    ui,
                    "Words you add here, or with “Add to dictionary” in the right-click menu, \
                     count as right in every worksheet.",
                );
            } else {
                words(ui, &own, OWN_HEIGHT, &mut remove);
            }
            if !ignored.is_empty() {
                ui.add_space(8.0);
                dialog_heading(ui, "Ignored in this worksheet");
                words(ui, &ignored, IGNORED_HEIGHT, &mut unignore);
            }
            dialog_close(ui, false)
        });
        if let Some(word) = remove {
            let saved = self.spell_checker.remove(&word);
            self.report_dictionary(saved);
        }
        if let Some(word) = unignore {
            self.change_spelling(|settings| settings.ignored.remove(&word));
        }
        if submitted {
            let word = std::mem::take(&mut state.word);
            let saved = self.spell_checker.add(&word);
            self.report_dictionary(saved);
            state.focus = true;
        }
        if !(cancel || ctx.input(|input| input.key_pressed(egui::Key::Escape))) {
            self.dictionary_dialog = Some(state);
        }
    }

    /// A checker with the user's words from beside the preferences.
    pub(super) fn spell_checker_for(preferences: Option<&Path>) -> SpellChecker {
        SpellChecker::new(preferences.and_then(SpellChecker::path_for_preferences))
    }
}

/// A word with a button that removes it. Returns whether it was clicked.
fn word_row(ui: &mut egui::Ui, word: &str, palette: &Palette) -> bool {
    const HEIGHT: f32 = 26.0;
    let size = Vec2::new(ui.available_width(), HEIGHT);
    let (row, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let place = egui::Rect::from_center_size(
        Pos2::new(row.right() - HEIGHT / 2.0, row.center().y),
        Vec2::splat(22.0),
    );
    let remove = Tool::new(Icon::Close, format!("Remove {word}")).icon_only();
    let response = ui.put(place, remove);
    ui.painter().text(
        Pos2::new(row.left() + 8.0, row.center().y),
        egui::Align2::LEFT_CENTER,
        word,
        chrome::ui_font(13.0),
        palette.chrome_ink,
    );
    response.on_hover_text("Remove this word").clicked()
}
