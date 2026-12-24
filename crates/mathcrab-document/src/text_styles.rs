//! Named looks of paragraphs, which a worksheet can change and add to.
//!
//! Text carries its look itself: a paragraph only remembers the name of its
//! style. Changing a style therefore visits every paragraph that uses it and
//! replaces what still looks like the old style. A word that was given another
//! color by hand keeps it.

use crate::{
    InlineNode, ListKind, NamedTextStyle, Paragraph, Region, RegionKind, RichTextDocument,
    TextAlignment, TextRunStyle, Worksheet,
};

/// Most styles a worksheet can hold.
pub const MAX_TEXT_STYLES: usize = 1024;

/// Longest name of a style in bytes.
pub const MAX_TEXT_STYLE_NAME_BYTES: usize = 256;

/// One named look of a paragraph.
#[derive(Debug, Clone, PartialEq)]
pub struct TextStyle {
    /// What paragraphs refer to; it stays the same when the style is renamed.
    pub id: NamedTextStyle,
    /// Name shown to the user.
    pub name: String,
    /// Look of the letters. The script position is not part of a style.
    pub format: TextRunStyle,
    /// Horizontal alignment.
    pub alignment: TextAlignment,
    /// List marker.
    pub list_kind: ListKind,
    /// Indentation level.
    pub indent_level: u8,
}

impl TextStyle {
    /// The look `id` has as long as the worksheet does not change it. Styles
    /// that only exist in a worksheet start as normal text.
    pub fn built_in(id: NamedTextStyle) -> Self {
        let centered = TextAlignment::Center;
        let left = TextAlignment::Left;
        let (name, font_size, bold, alignment) = match id {
            NamedTextStyle::Normal | NamedTextStyle::Custom(_) => ("Normal", None, false, left),
            NamedTextStyle::Title => ("Title", Some(26.0), true, centered),
            NamedTextStyle::Subtitle => ("Subtitle", Some(16.0), false, centered),
            NamedTextStyle::Heading1 => ("Heading 1", Some(20.0), true, left),
            NamedTextStyle::Heading2 => ("Heading 2", Some(16.0), true, left),
            NamedTextStyle::Heading3 => ("Heading 3", Some(14.0), true, left),
        };
        Self {
            id,
            name: name.to_owned(),
            format: TextRunStyle {
                font_size,
                bold,
                ..TextRunStyle::default()
            },
            alignment,
            list_kind: ListKind::None,
            indent_level: 0,
        }
    }

    /// Complete text that relies on the style for its look, as older files and
    /// imported ones hold it.
    pub fn complete(&self, run: &mut TextRunStyle) {
        if run.font_size.is_some() || self.format.font_size.is_none() {
            return;
        }
        run.font_size = self.format.font_size;
        run.bold |= self.format.bold;
        run.italic |= self.format.italic;
        run.underline |= self.format.underline;
        run.strikethrough |= self.format.strikethrough;
        for (value, inherited) in [
            (&mut run.font_family, &self.format.font_family),
            (&mut run.color, &self.format.color),
            (&mut run.highlight, &self.format.highlight),
        ] {
            if value.is_none() {
                value.clone_from(inherited);
            }
        }
    }

    /// Give `run` the look of `self` wherever it looks like `old`, or where
    /// `all` says that the whole paragraph looks the same.
    fn replace(&self, run: &mut TextRunStyle, old: &Self, all: &SameLook) {
        let (new, old) = (&self.format, &old.format);
        if all.font_family || run.font_family == old.font_family {
            run.font_family.clone_from(&new.font_family);
        }
        if all.font_size || run.font_size == old.font_size {
            run.font_size = new.font_size;
        }
        if all.bold || run.bold == old.bold {
            run.bold = new.bold;
        }
        if all.italic || run.italic == old.italic {
            run.italic = new.italic;
        }
        if all.underline || run.underline == old.underline {
            run.underline = new.underline;
        }
        if all.strikethrough || run.strikethrough == old.strikethrough {
            run.strikethrough = new.strikethrough;
        }
        if all.color || run.color == old.color {
            run.color.clone_from(&new.color);
        }
        if all.highlight || run.highlight == old.highlight {
            run.highlight.clone_from(&new.highlight);
        }
    }

    /// Update text that is not in a paragraph yet, such as the look of new
    /// text, after the style changed from `old`.
    pub fn update_run(&self, run: &mut TextRunStyle, old: &Self) {
        old.complete(run);
        self.replace(run, old, &SameLook::default());
    }

    /// Make `paragraph`, which looks like `old`, look like this style. What
    /// is the same in the whole paragraph is replaced; single words that look
    /// different keep their difference.
    pub fn apply(&self, paragraph: &mut Paragraph, old: &Self) {
        let mut runs = runs_mut(paragraph);
        for run in &mut runs {
            old.complete(run);
        }
        let same = SameLook::of(&runs);
        for run in runs {
            self.replace(run, old, &same);
        }
        let style = &mut paragraph.style;
        style.style_name = self.id;
        style.alignment = self.alignment;
        if style.list_kind == old.list_kind || self.list_kind != ListKind::None {
            style.list_kind = self.list_kind;
        }
        if style.indent_level == old.indent_level || self.indent_level != 0 {
            style.indent_level = self.indent_level;
        }
    }

    /// Update `paragraph` after its style changed from `old` to this.
    fn update(&self, paragraph: &mut Paragraph, old: &Self) {
        for run in runs_mut(paragraph) {
            self.update_run(run, old);
        }
        let style = &mut paragraph.style;
        style.style_name = self.id;
        if style.alignment == old.alignment {
            style.alignment = self.alignment;
        }
        if style.list_kind == old.list_kind {
            style.list_kind = self.list_kind;
        }
        if style.indent_level == old.indent_level {
            style.indent_level = self.indent_level;
        }
    }
}

/// Which parts of the look are the same in all of a paragraph.
#[derive(Default)]
struct SameLook {
    font_family: bool,
    font_size: bool,
    bold: bool,
    italic: bool,
    underline: bool,
    strikethrough: bool,
    color: bool,
    highlight: bool,
}

impl SameLook {
    fn of(runs: &[&mut TextRunStyle]) -> Self {
        let Some((first, rest)) = runs.split_first() else {
            return Self::default();
        };
        let same = |test: &dyn Fn(&TextRunStyle) -> bool| rest.iter().all(|run| test(run));
        Self {
            font_family: same(&|run| run.font_family == first.font_family),
            font_size: same(&|run| run.font_size == first.font_size),
            bold: same(&|run| run.bold == first.bold),
            italic: same(&|run| run.italic == first.italic),
            underline: same(&|run| run.underline == first.underline),
            strikethrough: same(&|run| run.strikethrough == first.strikethrough),
            color: same(&|run| run.color == first.color),
            highlight: same(&|run| run.highlight == first.highlight),
        }
    }
}

fn runs_mut(paragraph: &mut Paragraph) -> Vec<&mut TextRunStyle> {
    let mut runs = Vec::new();
    for inline in &mut paragraph.inlines {
        match inline {
            InlineNode::Run { style, .. } => runs.push(style),
            InlineNode::Hyperlink { runs: linked, .. } => {
                runs.extend(linked.iter_mut().map(|run| &mut run.style));
            }
            InlineNode::EmbeddedMath { .. } => {}
        }
    }
    runs
}

/// The styles a worksheet changes or adds.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextStyles {
    own: Vec<TextStyle>,
}

impl TextStyles {
    /// Styles that differ from the built-in ones, in a fixed order.
    pub fn own(&self) -> &[TextStyle] {
        &self.own
    }

    /// The style `id`. A style that is not in this worksheet, as after pasting
    /// from another one, is normal text.
    pub fn get(&self, id: NamedTextStyle) -> TextStyle {
        self.own
            .iter()
            .find(|style| style.id == id)
            .cloned()
            .unwrap_or_else(|| TextStyle::built_in(id))
    }

    /// Whether paragraphs can use `id`.
    pub fn contains(&self, id: NamedTextStyle) -> bool {
        id.custom_id().is_none() || self.own.iter().any(|style| style.id == id)
    }

    /// Whether `id` has another look than it comes with.
    pub fn is_changed(&self, id: NamedTextStyle) -> bool {
        self.own.iter().any(|style| style.id == id)
    }

    /// All styles: the built-in ones, then the added ones by name.
    pub fn all(&self) -> Vec<TextStyle> {
        let built_in = NamedTextStyle::BUILT_IN.iter().map(|id| self.get(*id));
        let mut added: Vec<TextStyle> = (self.own.iter())
            .filter(|style| style.id.custom_id().is_some())
            .cloned()
            .collect();
        added.sort_by_key(|style| style.name.to_lowercase());
        built_in.chain(added).collect()
    }

    /// Add `style` or replace the one with the same id.
    pub fn insert(&mut self, style: TextStyle) {
        self.own.retain(|own| own.id != style.id);
        if style == TextStyle::built_in(style.id) && style.id.custom_id().is_none() {
            return;
        }
        let at = self.own.partition_point(|own| own.id < style.id);
        self.own.insert(at, style);
    }

    /// Remove an added style, or give a built-in one its first look back.
    pub fn remove(&mut self, id: NamedTextStyle) {
        self.own.retain(|own| own.id != id);
    }

    /// Whether another style than `id` is called `name`.
    pub fn is_name_taken(&self, name: &str, id: Option<NamedTextStyle>) -> bool {
        let name = name.trim().to_lowercase();
        self.all()
            .iter()
            .any(|style| Some(style.id) != id && style.name.to_lowercase() == name)
    }

    /// An id for a new style called `name`. The same name gives the same id in
    /// every worksheet, so pasted text finds its style.
    pub fn new_id(&self, name: &str) -> NamedTextStyle {
        let mut id = NamedTextStyle::from_name(name);
        while self.is_changed(id) {
            let next = id.custom_id().unwrap_or_default().wrapping_add(1);
            id = NamedTextStyle::Custom(next);
        }
        id
    }

    /// `name`, with a number behind it if it is taken.
    pub fn free_name(&self, name: &str) -> String {
        if !self.is_name_taken(name, None) {
            return name.to_owned();
        }
        (2..)
            .map(|number| format!("{name} {number}"))
            .find(|name| !self.is_name_taken(name, None))
            .unwrap_or_default()
    }
}

impl Worksheet {
    /// Add `style`, or change the one with the same id together with all text
    /// that uses it.
    pub fn set_text_style(&mut self, style: TextStyle) {
        let old = self.text_styles.get(style.id);
        if self.text_styles.contains(style.id) {
            self.for_each_paragraph(&mut |paragraph| {
                if paragraph.style.style_name == style.id {
                    style.update(paragraph, &old);
                }
            });
        }
        if style.id == NamedTextStyle::Normal {
            style.update_run(&mut self.text_defaults.style, &old);
        }
        self.text_styles.insert(style);
    }

    /// Delete an added style; its text becomes normal text. A built-in style
    /// gets its first look back instead.
    pub fn remove_text_style(&mut self, id: NamedTextStyle) {
        if id.custom_id().is_none() {
            self.set_text_style(TextStyle::built_in(id));
            return;
        }
        let old = self.text_styles.get(id);
        let normal = self.text_styles.get(NamedTextStyle::Normal);
        self.for_each_paragraph(&mut |paragraph| {
            if paragraph.style.style_name == id {
                normal.update(paragraph, &old);
            }
        });
        self.text_styles.remove(id);
    }

    /// How many paragraphs use the style `id`.
    pub fn text_style_uses(&self, id: NamedTextStyle) -> usize {
        fn count(regions: &[Region], id: NamedTextStyle) -> usize {
            regions
                .iter()
                .map(|region| match &region.kind {
                    RegionKind::RichText(document) => (document.paragraphs.iter())
                        .filter(|paragraph| paragraph.style.style_name == id)
                        .count(),
                    _ => region
                        .nested()
                        .into_iter()
                        .map(|child| count(std::slice::from_ref(child), id))
                        .sum(),
                })
                .sum()
        }
        count(self.regions(), id)
    }

    /// Complete text of an imported file, which leaves the look of a paragraph
    /// to its style. Text with a style the file does not describe is normal.
    pub(crate) fn settle_imported_text_styles(&mut self) {
        let styles = self.text_styles.clone();
        self.for_each_paragraph(&mut |paragraph| {
            if !styles.contains(paragraph.style.style_name) {
                paragraph.style.style_name = NamedTextStyle::Normal;
            }
            let style = styles.get(paragraph.style.style_name);
            for run in runs_mut(paragraph) {
                style.complete(run);
            }
        });
    }

    fn for_each_paragraph(&mut self, change: &mut dyn FnMut(&mut Paragraph)) {
        fn document(document: &mut RichTextDocument, change: &mut dyn FnMut(&mut Paragraph)) {
            document.paragraphs.iter_mut().for_each(change);
        }
        fn block(region: &mut Region, change: &mut dyn FnMut(&mut Paragraph)) {
            match &mut region.kind {
                RegionKind::RichText(text) => document(text, change),
                RegionKind::Area(area) => {
                    for child in &mut area.children {
                        block(child, change);
                    }
                }
                RegionKind::SolveBlock(solve) => {
                    for child in &mut solve.children {
                        block(&mut child.region, change);
                    }
                }
                _ => {}
            }
        }
        for item in &mut self.regions {
            block(item, change);
        }
    }
}
