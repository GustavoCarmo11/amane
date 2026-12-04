use swash::FontRef;
use swash::scale::{Render, Source};
use swash::zeno::Format;

use crate::graphics::font;

// one letter turned into pixels: how much of each pixel it covers, 0 to 255
pub struct Letter {
    pub width: u32,
    pub height: u32,

    // where the pixels sit from the pen on the baseline
    pub left: f32,
    pub top: f32,

    pub coverage: Vec<u8>,
}

// none for a letter without pixels, like a space
pub fn rasterize(font: FontRef<'static>, id: u16, size: f32) -> Option<Letter> {
    font::with_context(|context| {
        let mut scaler = context
            .builder(font)
            .normalized_coords(font::coords(font))
            .size(size)
            .hint(true)
            .build();

        let image = Render::new(&[Source::Outline])
            .format(Format::Alpha)
            .render(&mut scaler, id)?;

        let placement = image.placement;

        if placement.width == 0 || placement.height == 0 {
            return None;
        }

        // Filtered samples can reach half a texel beyond the glyph. Keep a
        // transparent border both in the atlas and in standalone glyph images.
        let width = placement.width + 2;
        let height = placement.height + 2;
        let mut coverage = vec![0; (width * height) as usize];
        for (row, source) in image
            .data
            .chunks_exact(placement.width as usize)
            .enumerate()
        {
            let start = (row + 1) * width as usize + 1;
            coverage[start..start + source.len()].copy_from_slice(source);
        }

        Some(Letter {
            width,
            height,
            left: placement.left as f32 - 1.0,
            top: -placement.top as f32 - 1.0,
            coverage,
        })
    })
}
