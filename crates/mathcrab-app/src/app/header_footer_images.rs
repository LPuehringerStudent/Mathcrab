//! Textures of header/footer images, loaded once per image source.

use std::path::{Path, PathBuf};

use mathcrab_document::ImageSource;

use crate::document_regions;

/// One texture per distinct header/footer image source.
///
/// Display size is not part of the identity: images are scaled when painted,
/// so resizing one never loads another texture. Sources that fail to load are
/// remembered too, which keeps a missing file from being read every frame.
#[derive(Default)]
pub(super) struct HeaderFooterImages {
    base_dir: Option<PathBuf>,
    entries: Vec<(ImageSource, Option<egui::TextureHandle>)>,
}

impl HeaderFooterImages {
    /// Load sources seen for the first time and release those no longer used.
    pub(super) fn retain_and_load<'a>(
        &mut self,
        ctx: &egui::Context,
        base_dir: Option<&Path>,
        sources: impl Iterator<Item = &'a ImageSource>,
    ) {
        if self.base_dir.as_deref() != base_dir {
            self.base_dir = base_dir.map(Path::to_path_buf);
            self.forget_files();
        }
        let mut old = std::mem::take(&mut self.entries);
        for source in sources {
            if self.entries.iter().any(|(known, _)| known == source) {
                continue;
            }
            let entry = match old.iter().position(|(known, _)| known == source) {
                Some(index) => old.swap_remove(index),
                None => (source.clone(), load(ctx, base_dir, source)),
            };
            self.entries.push(entry);
        }
    }

    /// Forget images referenced by path so they are read again.
    pub(super) fn forget_files(&mut self) {
        self.entries
            .retain(|(source, _)| matches!(source, ImageSource::Embedded { .. }));
    }

    /// Texture of a loaded image source.
    pub(super) fn get(&self, source: &ImageSource) -> Option<&egui::TextureHandle> {
        self.entries
            .iter()
            .find(|(known, _)| known == source)
            .and_then(|(_, texture)| texture.as_ref())
    }
}

fn load(
    ctx: &egui::Context,
    base_dir: Option<&Path>,
    source: &ImageSource,
) -> Option<egui::TextureHandle> {
    let bytes = document_regions::image_source_bytes(source, base_dir).ok()?;
    let decoded = document_regions::decode_image_bytes(&bytes).ok()?;
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [decoded.width as usize, decoded.height as usize],
        &decoded.rgba,
    );
    Some(ctx.load_texture(
        "mathcrab-header-footer-image",
        image,
        egui::TextureOptions::LINEAR,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_document::ImageFormat;

    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

    #[test]
    fn textures_load_once_and_are_released_when_unused() {
        let ctx = egui::Context::default();
        let png = ImageSource::Embedded {
            format: ImageFormat::Png,
            base64: PNG.into(),
        };
        let missing = ImageSource::Path("does-not-exist.png".into());
        let mut images = HeaderFooterImages::default();
        images.retain_and_load(&ctx, None, [&png, &png, &missing].into_iter());
        assert_eq!(images.entries.len(), 2);
        let id = images.get(&png).expect("loaded texture").id();
        assert!(images.get(&missing).is_none());

        for _ in 0..3 {
            images.retain_and_load(&ctx, None, [&missing, &png].into_iter());
            assert_eq!(images.get(&png).unwrap().id(), id);
            assert_eq!(images.entries.len(), 2);
        }
        images.retain_and_load(&ctx, None, std::iter::empty());
        assert!(images.entries.is_empty());
    }
}
