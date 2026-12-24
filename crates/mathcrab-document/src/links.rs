//! Tags of blocks, and the links in text that lead to them.

use std::fmt;

use crate::{InlineNode, Region, RegionKind, Worksheet};

/// The most letters a tag may have.
pub const MAX_TAG_CHARS: usize = 100;

/// Why a block cannot have a tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TagError {
    /// The tag is longer than [`MAX_TAG_CHARS`].
    TooLong,
    /// The tag has a line break or another character that cannot be shown.
    ControlCharacter,
    /// Another block has this tag.
    Taken(String),
    /// There is no block with this id.
    NoBlock,
}

impl fmt::Display for TagError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLong => write!(f, "A tag can have at most {MAX_TAG_CHARS} characters"),
            Self::ControlCharacter => f.write_str("A tag must be on one line"),
            Self::Taken(tag) => write!(f, "Another block already has the tag “{tag}”"),
            Self::NoBlock => f.write_str("This block no longer exists"),
        }
    }
}

impl std::error::Error for TagError {}

/// Tag without the spaces around it and a typed `#` in front.
fn normalized(tag: &str) -> &str {
    let tag = tag.trim();
    tag.strip_prefix('#').unwrap_or(tag).trim()
}

pub(crate) fn check_tag(tag: &str) -> Result<(), TagError> {
    if tag.chars().count() > MAX_TAG_CHARS {
        return Err(TagError::TooLong);
    }
    if tag.chars().any(char::is_control) {
        return Err(TagError::ControlCharacter);
    }
    Ok(())
}

/// Where a link leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    /// A web page, an e-mail address or another address with a scheme.
    Address(String),
    /// The block with this tag in the same worksheet.
    Tag(String),
    /// Another file, and the tag of a block if it is a worksheet.
    File {
        /// Path, relative to the folder of the worksheet or absolute.
        path: String,
        /// Tag of the block to show.
        tag: Option<String>,
    },
}

impl LinkTarget {
    /// Read the address stored with a link.
    pub fn parse(address: &str) -> Self {
        let address = address.trim();
        if let Some(tag) = address.strip_prefix('#') {
            return Self::Tag(decoded(tag));
        }
        if let Some(path) = strip_scheme(address, "file") {
            let path = path.strip_prefix("//").unwrap_or(path);
            let path = path.strip_prefix("localhost/").unwrap_or(path);
            // `file:///C:/a` is `C:/a`.
            let drive = path.strip_prefix('/').filter(|rest| has_drive(rest));
            return Self::file(drive.unwrap_or(path));
        }
        if scheme(address).is_some() {
            return Self::Address(address.to_string());
        }
        let start = address.get(..4).unwrap_or_default();
        if start.eq_ignore_ascii_case("www.") {
            return Self::Address(format!("https://{address}"));
        }
        Self::file(address)
    }

    fn file(address: &str) -> Self {
        let (path, tag) = match address.rsplit_once('#') {
            Some((path, tag)) => (path, Some(decoded(tag)).filter(|tag| !tag.is_empty())),
            None => (address, None),
        };
        Self::File {
            path: decoded(path),
            tag,
        }
    }

    /// The address to store with a link; it has no spaces.
    pub fn to_address(&self) -> String {
        match self {
            Self::Address(address) => encoded(address.trim(), &[]),
            Self::Tag(tag) => format!("#{}", encoded(normalized(tag), &['%'])),
            Self::File { path, tag } => {
                let path = encoded(path.trim(), &['%', '#']);
                match tag.as_deref().map(normalized) {
                    Some(tag) if !tag.is_empty() => format!("{path}#{}", encoded(tag, &['%'])),
                    _ => path,
                }
            }
        }
    }
}

fn has_drive(path: &str) -> bool {
    let mut chars = path.chars();
    chars.next().is_some_and(|ch| ch.is_ascii_alphabetic()) && chars.next() == Some(':')
}

/// Scheme of an address. A single letter is the drive of a Windows path.
fn scheme(address: &str) -> Option<&str> {
    let (scheme, _) = address.split_once(':')?;
    let mut chars = scheme.chars();
    (scheme.len() > 1
        && chars.next().is_some_and(|ch| ch.is_ascii_alphabetic())
        && chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.')))
    .then_some(scheme)
}

fn strip_scheme<'a>(address: &'a str, name: &str) -> Option<&'a str> {
    let found = scheme(address)?;
    found
        .eq_ignore_ascii_case(name)
        .then(|| &address[found.len() + 1..])
}

/// `text` with spaces, control characters and `more` written as `%20`.
fn encoded(text: &str, more: &[char]) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_whitespace() || ch.is_control() || more.contains(&ch) {
            let mut bytes = [0; 4];
            for byte in ch.encode_utf8(&mut bytes).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// `text` with `%20` and the like as characters.
fn decoded(text: &str) -> String {
    let hex = |byte: u8| char::from(byte).to_digit(16);
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        let escape = (byte == b'%')
            .then(|| Some(hex(*bytes.get(index + 1)?)? * 16 + hex(*bytes.get(index + 2)?)?))
            .flatten()
            .and_then(|value| u8::try_from(value).ok());
        out.push(escape.unwrap_or(byte));
        index += if escape.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

impl Region {
    /// Blocks inside this area or solve block.
    pub fn children(&self) -> Vec<&Region> {
        match &self.kind {
            RegionKind::Area(area) => area.children.iter().collect(),
            RegionKind::SolveBlock(block) => {
                block.children.iter().map(|child| &child.region).collect()
            }
            _ => Vec::new(),
        }
    }

    fn children_mut(&mut self) -> Vec<&mut Region> {
        match &mut self.kind {
            RegionKind::Area(area) => area.children.iter_mut().collect(),
            RegionKind::SolveBlock(block) => block
                .children
                .iter_mut()
                .map(|child| &mut child.region)
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Remove the tags of this block and of all blocks inside it, except those
    /// for which `keep` is true.
    pub fn retain_tags(&mut self, keep: &impl Fn(&str) -> bool) {
        if !self.tag.as_deref().is_some_and(keep) {
            self.tag = None;
        }
        for child in self.children_mut() {
            child.retain_tags(keep);
        }
    }
}

impl Worksheet {
    /// All blocks with a tag from top to bottom, those inside areas and solve
    /// blocks included.
    pub fn tagged_blocks(&self) -> Vec<(&str, &Region)> {
        fn visit<'a>(region: &'a Region, found: &mut Vec<(&'a str, &'a Region)>) {
            found.extend(region.tag.as_deref().map(|tag| (tag, region)));
            for child in region.children() {
                visit(child, found);
            }
        }
        let mut found = Vec::new();
        for region in self.in_reading_order() {
            visit(region, &mut found);
        }
        found
    }

    /// The first block with this tag.
    pub fn block_with_tag(&self, tag: &str) -> Option<&Region> {
        let blocks = self.tagged_blocks();
        blocks
            .iter()
            .find(|(found, _)| *found == tag)
            .map(|(_, region)| *region)
    }

    /// Give the block `id` a tag, or take its tag away with an empty one. The
    /// links of this worksheet follow a changed tag. Returns whether anything
    /// changed.
    pub fn set_tag(&mut self, id: u64, tag: &str) -> Result<bool, TagError> {
        fn find(region: &mut Region, id: u64) -> Option<&mut Region> {
            if region.id == id {
                return Some(region);
            }
            region
                .children_mut()
                .into_iter()
                .find_map(|child| find(child, id))
        }
        let tag = normalized(tag);
        check_tag(tag)?;
        let taken = |(found, region): &(&str, &Region)| *found == tag && region.id != id;
        if self.tagged_blocks().iter().any(taken) {
            return Err(TagError::Taken(tag.to_string()));
        }
        let region = self
            .regions
            .iter_mut()
            .find_map(|region| find(region, id))
            .ok_or(TagError::NoBlock)?;
        let tag = Some(tag.to_string()).filter(|tag| !tag.is_empty());
        if region.tag == tag {
            return Ok(false);
        }
        let before = std::mem::replace(&mut region.tag, tag.clone());
        if let (Some(before), Some(tag)) = (before, tag)
            && self.block_with_tag(&before).is_none()
        {
            let address = LinkTarget::Tag(tag).to_address();
            for region in &mut self.regions {
                redirect_links(region, &LinkTarget::Tag(before.clone()), &address);
            }
        }
        Ok(true)
    }
}

fn redirect_links(region: &mut Region, from: &LinkTarget, address: &str) {
    if let RegionKind::RichText(document) = &mut region.kind {
        let inlines = document.paragraphs.iter_mut();
        for inline in inlines.flat_map(|paragraph| &mut paragraph.inlines) {
            if let InlineNode::Hyperlink { url, .. } = inline
                && LinkTarget::parse(url) == *from
            {
                *url = address.to_string();
            }
        }
    }
    for child in region.children_mut() {
        redirect_links(child, from, address);
    }
}
