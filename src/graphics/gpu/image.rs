use std::sync::Arc;

use vello::Scene;
use vello::peniko::{Blob, Fill, ImageAlphaType, ImageBrush, ImageData, ImageFormat, ImageQuality};

use crate::graphics::image::Bitmap;
use crate::graphics::{Area, Corners, Transform};

use super::convert::{affine, bezier};
use super::{Gpu, picture};

impl Gpu {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_image(
        &mut self,
        scene: &mut Scene,
        image: Arc<Bitmap>,
        transform: Transform,
        area: Area,
        radius: Corners,
        clip_transform: Transform,
        sampling_scale: Option<f32>,
    ) {
        let Some(clip) = area.trace(radius) else {
            return;
        };

        self.note_shown(&image);

        // Vello filters a single image level. Prepare a smaller source before
        // filtering an affine image that is much smaller than its bitmap.
        let scale = sampling_scale.unwrap_or_else(|| image_scale(transform));
        let level = mip_level(scale, image.width(), image.height());
        let source = self.image(&image, level);
        let to_original = Transform::from_scale(
            image.width() as f32 / source.width as f32,
            image.height() as f32 / source.height as f32,
        );
        let placement = to_original.post_concat(transform);
        let brush = ImageBrush::new(source).with_quality(image_quality(sampling_scale, level));

        scene.push_clip_layer(Fill::NonZero, affine(clip_transform), &bezier(&clip));

        scene.draw_image(&brush, affine(placement));

        scene.pop_layer();
    }

    /*
     * vello throws its image atlas away after a scene without images, but
     * still counts the images in it as uploaded, so they are sent again; the
     * atlas is shared, so any window's empty scene drops every window's images
     */
    pub(super) fn keep_atlas(&mut self, scene: &Scene) {
        if scene.encoding().resources.patches.is_empty() {
            self.atlas_drops.set(self.atlas_drops.get() + 1);

            return;
        }

        if self.atlas_seen == self.atlas_drops.get() {
            return;
        }

        {
            let mut vello = self.vello();
            for image in self.images.values().flatten() {
                vello.mark_override_image_dirty(image);
            }
            for glyph in self.glyphs.values().flatten() {
                vello.mark_override_image_dirty(glyph.image());
            }
        }

        self.atlas_seen = self.atlas_drops.get();
    }

    // a shown image stays where it is, so where it lives says which image it is
    fn image(&mut self, image: &Bitmap, level: usize) -> ImageData {
        let key = std::ptr::from_ref(image) as usize;
        let levels = self.images.entry(key).or_insert_with(|| {
            vec![image_data(
                picture::premultiplied(image),
                image.width(),
                image.height(),
            )]
        });

        while levels.len() <= level {
            let previous = levels.last().expect("the original image is always cached");
            let pixels = picture::halve(previous.data.data(), previous.width, previous.height);
            levels.push(image_data(
                pixels,
                (previous.width / 2).max(1),
                (previous.height / 2).max(1),
            ));
        }
        levels[level].clone()
    }
}

fn image_data(pixels: Vec<u8>, width: u32, height: u32) -> ImageData {
    ImageData {
        data: Blob::from(pixels),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::AlphaPremultiplied,
        width,
        height,
    }
}

fn image_scale(transform: Transform) -> f32 {
    transform
        .sx
        .hypot(transform.ky)
        .max(transform.kx.hypot(transform.sy))
}

fn mip_level(scale: f32, width: u32, height: u32) -> usize {
    let maximum = width.max(height).ilog2();
    ((-scale.log2()).max(0.0) as u32).min(maximum) as usize
}

fn image_quality(sampling_scale: Option<f32>, level: usize) -> ImageQuality {
    // A prepared preview near one texel per pixel needs only subpixel
    // interpolation. Mitchell filtering averages neighboring texels even
    // at pixel centers, softening details already filtered by the mip level.
    // The layout scale keeps the filter independent of the panel's wobble.
    let near_native = sampling_scale.is_some_and(|scale| {
        let mip_scale = scale * (1_u32 << level) as f32;
        (mip_scale - 1.0).abs() <= 1.0 / 64.0
    });
    if near_native {
        ImageQuality::Medium
    } else {
        ImageQuality::High
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn affine_images_pick_a_prefiltered_level_without_enlarging_it() {
        let affine = Transform::from_scale(0.2, 0.23).post_concat(Transform::from_rotate(18.0));

        assert_eq!(mip_level(image_scale(affine), 801, 451), 2);
        assert_eq!(mip_level(0.9, 32, 32), 0);
        assert_eq!(mip_level(0.001, 6, 5), 2);
    }

    #[test]
    fn stable_previews_keep_native_mip_detail() {
        assert_eq!(image_quality(Some(1.0), 0), ImageQuality::Medium);
        assert_eq!(image_quality(Some(0.5), 1), ImageQuality::Medium);
        assert_eq!(image_quality(Some(0.497), 1), ImageQuality::Medium);
        assert_eq!(image_quality(Some(0.31), 1), ImageQuality::High);
        assert_eq!(image_quality(None, 0), ImageQuality::High);
    }
}
