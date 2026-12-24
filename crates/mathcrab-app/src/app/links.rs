//! Links in text and the tags they lead to: both dialogs, the hint over a
//! link, and what happens when it is followed.

use mathcrab_document::{LinkTarget, Region, TagError};

use super::chrome::{MenuRow, Tool, segmented};
use super::dialogs::{dialog, dialog_buttons, dialog_field, dialog_heading, dialog_note};
use super::*;
use crate::rich_text_editor::HyperlinkOperation;

const WIDTH: f32 = 420.0;
/// Height of the list of tags; longer lists scroll.
const LIST_HEIGHT: f32 = 132.0;

/// Files that would run as a program instead of being shown.
const PROGRAMS: [&str; 22] = [
    "app", "appimage", "bat", "cmd", "com", "cpl", "desktop", "exe", "hta", "jar", "js", "jse",
    "lnk", "msi", "ps1", "reg", "scr", "sh", "url", "vbe", "vbs", "wsf",
];

/// The kinds of targets in the link dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LinkKind {
    Web,
    Block,
    File,
}

/// Tag of a block, with a few words about the block.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TagChoice {
    tag: String,
    block: String,
}

impl TagChoice {
    fn all(worksheet: &mathcrab_document::Worksheet) -> Vec<Self> {
        let blocks = worksheet.tagged_blocks();
        let choice = |(tag, region): (&str, &Region)| Self {
            tag: tag.to_owned(),
            block: summary(&region.kind),
        };
        blocks.into_iter().map(choice).collect()
    }
}

/// The first line of what is in a block, shortened.
fn summary(kind: &RegionKind) -> String {
    const LONGEST: usize = 34;
    let text = clipboard_region_summary(kind);
    let line = text.lines().find(|line| !line.trim().is_empty());
    let line = line.unwrap_or_default().trim();
    let line = &without_outer_parentheses(line);
    if line.chars().count() <= LONGEST {
        return line.to_owned();
    }
    let start: String = line.chars().take(LONGEST - 1).collect();
    format!("{}…", start.trim_end())
}

/// `a := (b + c)` as `a := b + c`.
fn without_outer_parentheses(line: &str) -> String {
    let inner = |(name, value): (&str, &str)| {
        let value = value.strip_prefix('(')?.strip_suffix(')')?;
        let mut depth = 0;
        let closed_early = value.chars().any(|c| {
            depth += i32::from(c == '(') - i32::from(c == ')');
            depth < 0
        });
        (!closed_early).then(|| format!("{name} := {value}"))
    };
    line.split_once(" := ")
        .and_then(inner)
        .unwrap_or_else(|| line.to_owned())
}

/// The link being added or changed.
#[derive(Debug, Clone)]
pub(super) struct LinkDialog {
    region_id: u64,
    dialog: HyperlinkDialog,
    kind: LinkKind,
    address: String,
    /// Chosen block of this worksheet.
    tag: String,
    path: String,
    /// Chosen block of the other worksheet, empty for its start.
    file_tag: String,
    /// The tags in the other worksheet, and the path they were read from.
    file_tags: (String, Vec<TagChoice>),
    focus: bool,
}

impl LinkDialog {
    fn new(region_id: u64, dialog: HyperlinkDialog) -> Self {
        let mut state = Self {
            region_id,
            kind: LinkKind::Web,
            address: String::new(),
            tag: String::new(),
            path: String::new(),
            file_tag: String::new(),
            file_tags: Default::default(),
            focus: true,
            dialog,
        };
        if let Some(url) = &state.dialog.original_url {
            match LinkTarget::parse(url) {
                LinkTarget::Address(_) => state.address = url.clone(),
                LinkTarget::Tag(tag) => (state.kind, state.tag) = (LinkKind::Block, tag),
                LinkTarget::File { path, tag } => {
                    state.kind = LinkKind::File;
                    state.path = path;
                    state.file_tag = tag.unwrap_or_default();
                }
            }
        }
        state
    }

    /// The address of the chosen target, empty if none is chosen.
    fn url(&self) -> String {
        match self.kind {
            LinkKind::Web => web_address(&self.address),
            LinkKind::Block if self.tag.is_empty() => String::new(),
            LinkKind::Block => LinkTarget::Tag(self.tag.clone()).to_address(),
            LinkKind::File if self.path.trim().is_empty() => String::new(),
            LinkKind::File => LinkTarget::File {
                path: self.path.trim().to_owned(),
                tag: Some(self.file_tag.clone()),
            }
            .to_address(),
        }
    }
}

/// What was typed as a web address, with the scheme people leave out.
fn web_address(typed: &str) -> String {
    let typed = typed.trim();
    match LinkTarget::parse(typed) {
        LinkTarget::File { path, .. } if !path.is_empty() => {
            let (host, _) = typed.split_once('/').unwrap_or((typed, ""));
            let scheme = if host.contains('@') {
                "mailto:"
            } else {
                "https://"
            };
            LinkTarget::Address(format!("{scheme}{typed}")).to_address()
        }
        LinkTarget::File { .. } => String::new(),
        target => target.to_address(),
    }
}

/// The tag of a block being typed.
#[derive(Debug, Clone)]
pub(super) struct TagDialog {
    region_id: u64,
    text: String,
    /// The block has a tag already.
    tagged: bool,
    error: Option<TagError>,
    focus: bool,
}

/// List to choose a tag from. Returns whether one was double-clicked.
fn tag_list(
    ui: &mut egui::Ui,
    first: Option<&str>,
    tags: &[TagChoice],
    chosen: &mut String,
) -> bool {
    let palette = Palette::for_theme(ui.visuals().dark_mode);
    let mut done = false;
    let frame = egui::Frame::new()
        .fill(palette.field)
        .stroke(Stroke::new(1.0, palette.field_border))
        .corner_radius(5.0)
        .inner_margin(4.0);
    frame.show(ui, |ui| {
        egui::ScrollArea::vertical()
            .max_height(LIST_HEIGHT)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                    ui.set_min_width(ui.available_width());
                    let mut row = |label: &str, block: &str, tag: &str| {
                        let row = MenuRow::choice(label, chosen == tag).example(block);
                        let response = ui.add(row);
                        if response.clicked() {
                            tag.clone_into(chosen);
                        }
                        done |= response.double_clicked();
                    };
                    if let Some(first) = first {
                        row(first, "", "");
                    }
                    for choice in tags {
                        row(&choice.tag, &choice.block, &choice.tag);
                    }
                });
            });
    });
    done
}

fn is_worksheet(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("mcrab") || extension.eq_ignore_ascii_case("mcdx")
    })
}

impl MathcrabApp {
    pub(super) fn open_hyperlink_dialog(&mut self) -> bool {
        if !self.active_rich_text_editing() {
            self.status_error =
                Some("Select or edit a rich text box to insert a hyperlink".to_string());
            return false;
        }
        let Some(region_id) = self.editor.active_region() else {
            return false;
        };
        self.commit_active_embedded_edit();
        let link = self
            .editor
            .active_rich_text_editor_mut()
            .and_then(|editor| {
                editor.hyperlink_edit_target().map(|(url, start, end)| {
                    editor.set_selection(start, end);
                    (url, editor.selected_text())
                })
            });
        let dialog = match link {
            Some((url, text)) => HyperlinkDialog::new_edit(&url, &text),
            None => {
                let editor = self.editor.active_rich_text_editor();
                let selected = editor.map(RichTextEditor::selected_text);
                HyperlinkDialog::new_insert(&selected.unwrap_or_default())
            }
        };
        self.link_dialog = Some(LinkDialog::new(region_id, dialog));
        true
    }

    /// Remove the link at the cursor and keep its text.
    pub(super) fn remove_link(&mut self) -> bool {
        self.apply_rich_edit("remove link", |editor| editor.remove_hyperlink())
    }

    pub(super) fn show_link_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.link_dialog.take() else {
            return;
        };
        let editing = state.dialog.original_url.is_some();
        let title = if editing { "Edit link" } else { "Insert link" };
        let tags = match state.kind {
            LinkKind::Block => TagChoice::all(&self.document.worksheet),
            _ => Vec::new(),
        };
        if state.kind == LinkKind::File && state.file_tags.0 != state.path {
            let found = self
                .linked_path(state.path.trim())
                .filter(|path| is_worksheet(path) && path.is_file())
                .and_then(|path| load_document(&path).ok())
                .map(|document| TagChoice::all(&document.worksheet));
            state.file_tags = (state.path.clone(), found.unwrap_or_default());
        }
        let mut remove = false;
        let mut submitted = false;
        let mut browse = false;
        let (apply, cancel) = dialog(ctx, "hyperlink", title, WIDTH, |ui| {
            let entered = |ui: &egui::Ui, field: &egui::Response| {
                field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter))
            };
            let mut changed = false;
            dialog_heading(ui, "Link to");
            segmented(ui, |ui| {
                for (kind, name) in [
                    (LinkKind::Web, "Web page"),
                    (LinkKind::Block, "Block on this worksheet"),
                    (LinkKind::File, "File"),
                ] {
                    let choice = Tool::text(name).selected(state.kind == kind);
                    if ui.add(choice).clicked() && state.kind != kind {
                        state.kind = kind;
                        state.focus = true;
                        changed = true;
                    }
                }
            });
            ui.add_space(8.0);
            let focus = std::mem::take(&mut state.focus);
            match state.kind {
                LinkKind::Web => {
                    dialog_heading(ui, "Address");
                    let field = dialog_field(ui, &mut state.address, "https://example.com", WIDTH);
                    if focus {
                        field.request_focus();
                    }
                    changed |= field.changed();
                    submitted |= entered(ui, &field);
                }
                LinkKind::Block if tags.is_empty() => {
                    dialog_heading(ui, "Block");
                    dialog_note(
                        ui,
                        "No block has a tag yet. Right-click a block and choose “Add tag…” \
                         to give it one.",
                    );
                }
                LinkKind::Block => {
                    dialog_heading(ui, "Block with the tag");
                    submitted |= tag_list(ui, None, &tags, &mut state.tag);
                }
                LinkKind::File => {
                    dialog_heading(ui, "File");
                    let row = Vec2::new(WIDTH, 30.0);
                    let centered = egui::Layout::left_to_right(egui::Align::Center);
                    ui.allocate_ui_with_layout(row, centered, |ui| {
                        let button = Tool::text("Browse…").dialog();
                        let gap = 8.0;
                        ui.spacing_mut().item_spacing.x = gap;
                        let width = WIDTH - button.width(ui) - gap;
                        let field = dialog_field(ui, &mut state.path, "report.mcrab", width);
                        if focus {
                            field.request_focus();
                        }
                        changed |= field.changed();
                        submitted |= entered(ui, &field);
                        browse = ui.add(button).clicked();
                    });
                    if !state.file_tags.1.is_empty() {
                        ui.add_space(8.0);
                        dialog_heading(ui, "Show");
                        let start = Some("Start of the worksheet");
                        let tags = &state.file_tags.1;
                        submitted |= tag_list(ui, start, tags, &mut state.file_tag);
                    }
                }
            }
            ui.add_space(8.0);
            dialog_heading(ui, "Text to show");
            let text = ui
                .add_enabled_ui(state.dialog.can_edit_text, |ui| {
                    dialog_field(ui, &mut state.dialog.text, "Same as the address", WIDTH)
                })
                .inner;
            submitted |= entered(ui, &text);
            if changed {
                state.dialog.error = None;
            }
            if let Some(error) = &state.dialog.error {
                ui.add_space(6.0);
                let palette = Palette::for_theme(ui.visuals().dark_mode);
                ui.colored_label(palette.status_error, error);
            }
            let action = if editing { "Update" } else { "Insert" };
            dialog_buttons(ui, action, "Link the selected text", |ui| {
                if editing {
                    remove = ui.add(Tool::text("Remove link").dialog()).clicked();
                }
            })
        });
        let active = self.editor.active_region() == Some(state.region_id);
        if browse && let Some(path) = rfd::FileDialog::new().pick_file() {
            state.path = self.path_to_store(&path);
            state.file_tag.clear();
            state.dialog.error = None;
        }
        if remove && active {
            self.remove_link();
        }
        if cancel || remove || ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            return;
        }
        if !apply && !submitted {
            self.link_dialog = Some(state);
            return;
        }
        state.dialog.url = state.url();
        if state.dialog.url.is_empty() {
            let missing = match state.kind {
                LinkKind::Web => "Enter an address",
                LinkKind::Block => "Choose a block",
                LinkKind::File => "Choose a file",
            };
            state.dialog.error = Some(missing.to_owned());
        } else if state.kind != LinkKind::Web && state.dialog.text.trim().is_empty() {
            state.dialog.text = match LinkTarget::parse(&state.dialog.url) {
                LinkTarget::Tag(tag) => tag,
                _ => state.path.clone(),
            };
        }
        if state.dialog.error.is_none() && state.dialog.validate() && active {
            let url = state.dialog.url.clone();
            let text = Some(state.dialog.text.clone()).filter(|text| !text.is_empty());
            let mut error = None;
            let same = state.dialog.operation() == HyperlinkOperation::None;
            let done = same
                || self.apply_rich_edit("insert link", |editor| {
                    error = editor.apply_hyperlink(&url, text.as_deref()).err();
                    error.is_none()
                });
            if done {
                return;
            }
            state.dialog.error = error;
        }
        self.link_dialog = Some(state);
    }

    /// `path` as a link stores it: relative if it is in the folder of the
    /// worksheet, so that both can be moved together.
    fn path_to_store(&self, path: &Path) -> String {
        let folder = self.document.source().and_then(Path::parent);
        let relative = folder.and_then(|folder| path.strip_prefix(folder).ok());
        relative
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }

    /// Where a linked file is. `None` for a relative path while the worksheet
    /// has no folder.
    fn linked_path(&self, path: &str) -> Option<PathBuf> {
        #[cfg(not(windows))]
        let path = &path.replace('\\', "/");
        let path = Path::new(path);
        if path.is_absolute() {
            return Some(path.to_owned());
        }
        let folder = self.document.source()?.parent()?;
        Some(folder.join(path))
    }

    /// Go where a link leads.
    pub(super) fn follow_link(&mut self, address: &str, ctx: &egui::Context) {
        self.status_error = None;
        match LinkTarget::parse(address) {
            LinkTarget::Address(address) => ctx.open_url(egui::OpenUrl::new_tab(address)),
            LinkTarget::Tag(tag) => {
                self.show_tagged_block(&tag);
            }
            LinkTarget::File { path, tag } => self.open_linked_file(&path, tag.as_deref()),
        }
    }

    fn open_linked_file(&mut self, name: &str, tag: Option<&str>) {
        let Some(path) = self.linked_path(name) else {
            self.status_error = Some(format!(
                "Save this worksheet first: “{name}” is looked for in the same folder"
            ));
            return;
        };
        if !path.exists() {
            self.status_error = Some(format!("There is no file {}", path.display()));
            return;
        }
        if is_worksheet(&path) {
            let same = |other: &Path| {
                other == path
                    || matches!(
                        (other.canonicalize(), path.canonicalize()),
                        (Ok(other), Ok(path)) if other == path
                    )
            };
            let here = self.document.source().is_some_and(same);
            let open = self
                .workspace
                .tabs()
                .iter()
                .position(|tab| tab.document.source().is_some_and(same));
            let shown = match open {
                _ if here => true,
                Some(index) => self.switch_to_tab(index),
                None => self.open_path(&path),
            };
            if shown && let Some(tag) = tag {
                self.show_tagged_block(tag);
            }
            return;
        }
        let program = path.extension().is_some_and(|extension| {
            PROGRAMS
                .iter()
                .any(|program| extension.eq_ignore_ascii_case(program))
        });
        if program {
            self.status_error = Some(format!(
                "“{name}” is a program, and links do not start programs"
            ));
        } else if let Err(error) = crate::platform::open_file(&path) {
            self.status_error = Some(format!("Cannot open “{name}”: {error}"));
        }
    }

    /// Select the block with this tag and scroll to it.
    fn show_tagged_block(&mut self, tag: &str) -> bool {
        let block = self.document.worksheet.block_with_tag(tag);
        let Some(id) = block.map(|region| region.id) else {
            self.status_error = Some(format!("No block has the tag “{tag}”"));
            return false;
        };
        self.finish_editing();
        self.reveal_block(id, "expand area for link");
        true
    }

    /// Select a block and scroll to it. Areas around it are expanded.
    pub(super) fn reveal_block(&mut self, id: u64, label: &str) -> bool {
        let worksheet = &self.document.worksheet;
        let Some(top) = document_regions::top_level_region_id(worksheet, id) else {
            return false;
        };
        let hidden = document_regions::ancestor_areas(worksheet, id)
            .into_iter()
            .any(|area| {
                worksheet.region(area).is_some_and(
                    |region| matches!(&region.kind, RegionKind::Area(area) if area.collapsed),
                )
            });
        if hidden {
            self.flush_editor_journal();
            let before = self.capture_snapshot();
            if document_regions::expand_ancestors_for_region(&mut self.document.worksheet, id) {
                self.finish_structural(label, before);
            }
        }
        self.sync_sheet_if_needed();
        // The lines of a solve block may only be shown as part of it.
        let shown = if self.sheet.bounds_for_id(id).is_some() {
            id
        } else {
            top
        };
        self.model.set_selection(Some(shown));
        self.current_page = self
            .sheet
            .regions
            .iter()
            .find(|region| region.id == shown)
            .map(|region| region.page)
            .or_else(|| self.document.worksheet.region_page(top))
            .unwrap_or(self.current_page);
        self.pending_region_focus = Some(shown);
        self.scroll_region_into_view(shown);
        true
    }

    /// Address of the link at a point of the worksheet.
    pub(super) fn link_at(&self, doc_point: Point, painter: &egui::Painter) -> Option<String> {
        let id = self.sheet.hit_test(doc_point)?;
        if let Some(geometry) = &self.active_rich_geometry
            && geometry.region_id == id
            && self.editor.active_region() == Some(id)
        {
            let local = Point {
                x: doc_point.x - geometry.content_origin.x,
                y: doc_point.y - geometry.content_origin.y,
            };
            return geometry.layout.link_at(local).map(str::to_owned);
        }
        let region = self.sheet.regions.iter().find(|region| region.id == id)?;
        let RegionDisplayKind::RichText {
            document, outcomes, ..
        } = &region.kind
        else {
            return None;
        };
        let mut inlines = (document.paragraphs.iter()).flat_map(|paragraph| &paragraph.inlines);
        if !inlines.any(|inline| matches!(inline, InlineNode::Hyperlink { .. })) {
            return None;
        }
        let origin = self.sheet.page_origin(region.page);
        let local = Point {
            x: doc_point.x - origin.x - region.pos.x - REGION_PADDING,
            y: doc_point.y - origin.y - region.pos.y - REGION_PADDING,
        };
        let width = (region.bounds.width - 2.0 * REGION_PADDING).max(1.0);
        let zoom = self.model.view.zoom();
        let layout = layout_rich_region(document, outcomes, width, painter, zoom, None, false);
        layout.link_at(local).map(str::to_owned)
    }

    /// The block a tag command is about: the edited or the only selected one.
    pub(super) fn tag_target(&self) -> Option<&Region> {
        let id = match self.editor.active_region() {
            Some(id) => id,
            None if self.selected_ids().len() == 1 => self.model.selected_region?,
            None => return None,
        };
        document_regions::find_region(&self.document.worksheet, id)
    }

    /// Show the tag of the selected block above its right corner.
    pub(super) fn paint_block_tag(
        &self,
        painter: &egui::Painter,
        canvas_min: Pos2,
        palette: Palette,
    ) {
        let Some(region) = self.tag_target() else {
            return;
        };
        let Some(tag) = &region.tag else { return };
        let shown = (self.sheet.regions.iter())
            .find(|shown| shown.id == region.id)
            .map(|shown| self.sheet.region_rect(shown))
            .or_else(|| {
                let shown = self.sheet.document_region(region.id)?;
                Some(self.sheet.document_region_rect(shown))
            });
        let Some(rect) = shown else { return };
        let screen = doc_rect_to_screen(&self.model.view, rect, canvas_min);
        painter.text(
            screen.right_top() - Vec2::new(0.0, 3.0),
            egui::Align2::RIGHT_BOTTOM,
            format!("#{tag}"),
            egui::FontId::proportional(11.0),
            palette.selection_border,
        );
    }

    pub(super) fn open_tag_dialog(&mut self) {
        let Some(region) = self.tag_target() else {
            return;
        };
        self.tag_dialog = Some(TagDialog {
            region_id: region.id,
            text: region.tag.clone().unwrap_or_default(),
            tagged: region.tag.is_some(),
            error: None,
            focus: true,
        });
    }

    pub(super) fn show_tag_dialog(&mut self, ctx: &egui::Context) {
        const WIDTH: f32 = 340.0;
        let Some(mut state) = self.tag_dialog.take() else {
            return;
        };
        let title = if state.tagged { "Edit tag" } else { "Add tag" };
        let mut remove = false;
        let mut submitted = false;
        let (apply, cancel) = dialog(ctx, "tag", title, WIDTH, |ui| {
            dialog_heading(ui, "Name of this block");
            let field = dialog_field(ui, &mut state.text, "Results", WIDTH);
            if std::mem::take(&mut state.focus) {
                field.request_focus();
                super::menus::select_all(ui, field.id, &state.text);
            }
            if field.changed() {
                state.error = None;
            }
            submitted = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            ui.add_space(4.0);
            match &state.error {
                Some(error) => {
                    let palette = Palette::for_theme(ui.visuals().dark_mode);
                    ui.colored_label(palette.status_error, error.to_string());
                }
                None => dialog_note(ui, "Links in text can lead to a block with a tag."),
            }
            let action = if state.tagged { "Rename" } else { "Add" };
            dialog_buttons(ui, action, "Name the block", |ui| {
                if state.tagged {
                    remove = ui.add(Tool::text("Remove tag").dialog()).clicked();
                }
            })
        });
        if cancel || ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            return;
        }
        if remove {
            state.text.clear();
        }
        if (apply || submitted || remove)
            && match self.set_block_tag(state.region_id, &state.text) {
                Ok(()) => true,
                Err(error) => {
                    state.error = Some(error);
                    false
                }
            }
        {
            return;
        }
        self.tag_dialog = Some(state);
    }

    /// Give a block a tag, or remove it with an empty one. Links of this
    /// worksheet follow the change.
    pub(super) fn set_block_tag(&mut self, id: u64, tag: &str) -> Result<(), TagError> {
        let mut result = Ok(false);
        // Find out first, because changing the worksheet ends the editing.
        self.document.worksheet.clone().set_tag(id, tag)?;
        self.change_worksheet_text("change tag", |sheet| result = sheet.set_tag(id, tag));
        result.map(|_| ())
    }
}

/// Tell where the link under the pointer leads, once it rests there.
pub(super) fn show_link_hint(ui: &egui::Ui, pointer: Pos2, address: &str) {
    let rested = ui.input(|input| input.pointer.time_since_last_movement());
    let delay = ui.style().interaction.tooltip_delay;
    if rested < delay {
        let wait = std::time::Duration::from_secs_f32(delay - rested);
        ui.ctx().request_repaint_after(wait);
        return;
    }
    let target = match LinkTarget::parse(address) {
        LinkTarget::Address(address) => address,
        LinkTarget::Tag(tag) => format!("Block “{tag}”"),
        LinkTarget::File {
            path,
            tag: Some(tag),
        } => format!("{path}, block “{tag}”"),
        LinkTarget::File { path, tag: None } => path,
    };
    let around = egui::Rect::from_center_size(pointer, Vec2::splat(18.0));
    egui::Tooltip::always_open(
        ui.ctx().clone(),
        ui.layer_id(),
        egui::Id::unique("link-hint"),
        egui::PopupAnchor::ParentRect(around),
    )
    .show(|ui| {
        ui.label(target);
        ui.weak("Ctrl+click to follow the link");
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_web_addresses_get_the_scheme_people_leave_out() {
        for (typed, address) in [
            ("https://example.com/a b", "https://example.com/a%20b"),
            ("example.com/page", "https://example.com/page"),
            ("www.example.com", "https://www.example.com"),
            ("me@example.com", "mailto:me@example.com"),
            ("mailto:me@example.com", "mailto:me@example.com"),
            ("#Results", "#Results"),
            ("  ", ""),
        ] {
            assert_eq!(web_address(typed), address, "{typed}");
        }
    }

    #[test]
    fn the_list_shows_equations_as_they_were_typed() {
        for (line, shown) in [
            ("a := (b + c)", "a := b + c"),
            ("a := (b + c)*(d + e)", "a := (b + c)*(d + e)"),
            ("a := 2", "a := 2"),
        ] {
            assert_eq!(without_outer_parentheses(line), shown);
        }
    }

    #[test]
    fn the_dialog_shows_what_a_link_leads_to() {
        for (url, kind) in [
            ("https://example.com", LinkKind::Web),
            ("#My%20block", LinkKind::Block),
            ("other.mcrab#Results", LinkKind::File),
            ("notes/data.csv", LinkKind::File),
        ] {
            let dialog = LinkDialog::new(1, HyperlinkDialog::new_edit(url, "text"));
            assert_eq!(dialog.kind, kind, "{url}");
            assert_eq!(dialog.url(), url);
        }
    }
}
