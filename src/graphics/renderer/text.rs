use std::cell::RefCell;
use std::collections::HashMap;

use swash::FontRef;

use crate::graphics::{Area, BezierPath, Color, Outline, Renderer, Transform, font};

use super::Command;

thread_local! {
    // each letter's outline, read from the font once; swash gives every font its own key
    static OUTLINES: RefCell<HashMap<(u64, u16), Option<BezierPath>>> =
        RefCell::new(HashMap::new());
}

impl Renderer {
    /*
     * letters are drawn as small cached pictures, which the gpu handles far
     * faster than outlines; only rotated or stretched text needs the outlines
     */
    pub fn text(
        &mut self,
        content: &str,
        font: FontRef<'static>,
        size: f32,
        color: Color,
        area: Area,
    ) {
        let scale = self.raster_scale;
        let placement =
            Transform::from_scale(scale.recip(), scale.recip()).post_concat(self.transform);
        if can_filter_glyphs(placement) {
            self.text_pictures(content, font, size * scale, color, area, placement);
        } else {
            self.text_outlines(content, font, size, color, area);
        }
    }

    // Keep letter spacing stable while allowing the line to move by fractions of a pixel.
    fn text_pictures(
        &mut self,
        content: &str,
        font: FontRef<'static>,
        pixel_size: f32,
        color: Color,
        area: Area,
        placement: Transform,
    ) {
        let ascent = font.metrics(font::coords(font)).scale(pixel_size).ascent;
        let line_x = area.x * self.raster_scale;
        let baseline = area.y * self.raster_scale + ascent.round();

        let mut pen = 0.0;

        for letter in content.chars() {
            let measured = font::measure_letter(font, letter, pixel_size);

            let letter_x = line_x + f32::round(pen);

            pen += measured.advance;

            self.commands.push(Command::Glyph {
                font: measured.font,
                id: measured.id,
                size: pixel_size,
                color,
                transform: Transform::from_translate(letter_x, baseline).post_concat(placement),
            });
        }
    }

    fn text_outlines(
        &mut self,
        content: &str,
        font: FontRef<'static>,
        size: f32,
        color: Color,
        area: Area,
    ) {
        let ascent = font.metrics(font::coords(font)).scale(size).ascent;

        let baseline = area.y + ascent;

        let mut pen_x = area.x;

        for letter in content.chars() {
            let measured = font::measure_letter(font, letter, size);

            let letter_x = pen_x;

            pen_x += measured.advance;

            // a space has no outline but still moves the pen
            let Some(path) = outline(measured.font, measured.id) else {
                continue;
            };

            let face_units = measured.units;

            // fonts point y upward, the screen points it downward
            let letter_transform =
                Transform::from_row(face_units, 0.0, 0.0, -face_units, letter_x, baseline);
            let transform = letter_transform.post_concat(self.transform);

            self.commands.push(Command::Fill {
                path,
                transform,
                color,
            });
        }
    }
}

fn can_filter_glyphs(placement: Transform) -> bool {
    // Mild distortion uses the same bitmap as the resting state. Outlines remain
    // appropriate when the transform would substantially resize a glyph.
    [
        placement.sx.hypot(placement.ky),
        placement.sy.hypot(placement.kx),
    ]
    .into_iter()
    .all(|scale| (0.75..=1.25).contains(&scale))
}

fn outline(font: FontRef<'static>, id: u16) -> Option<BezierPath> {
    let key = (font.key.value(), id);

    OUTLINES.with_borrow_mut(|outlines| {
        let path = outlines
            .entry(key)
            .or_insert_with(|| read_outline(font, id));

        path.clone()
    })
}

fn read_outline(font: FontRef<'static>, id: u16) -> Option<BezierPath> {
    font::with_context(|context| {
        // no size keeps the outline in the font's own units
        let mut scaler = context
            .builder(font)
            .normalized_coords(font::coords(font))
            .build();

        let shape = scaler.scale_outline(id)?;

        Outline::new().read(shape.path()).finish()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyphs_keep_their_output_scale_and_fractional_motion_under_shear() {
        let font = font::load_weighted(None, crate::graphics::Weight::Regular);
        let mut renderer = Renderer::new(1.25);
        let panel = Transform::from_row(1.0, 0.0, 0.04, 1.0, 0.2, 0.4);
        renderer.transformed(panel, |renderer| {
            renderer.text(
                "A",
                font,
                20.0,
                Color::WHITE,
                Area::new(0.0, 0.0, 80.0, 30.0),
            );
        });

        let commands = renderer.finish();
        let [
            Command::Glyph {
                size, transform, ..
            },
        ] = commands.as_slice()
        else {
            panic!("expected a single cached glyph");
        };
        assert_eq!(*size, 25.0);
        assert!((transform.kx - 0.04).abs() < 0.0001);
        assert!((transform.ty.fract() - 0.5).abs() < 0.0001);
    }
}
