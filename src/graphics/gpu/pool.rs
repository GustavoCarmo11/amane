use vello::wgpu::{
    Color, LoadOp, Operations, RenderPassColorAttachment, RenderPassDescriptor, StoreOp, Texture,
    TextureUsages,
};

use super::{Gpu, texture};

/*
 * textures the size of the window are needed several times a frame,
 * so finished ones are kept and handed out again instead of allocated
 */
impl Gpu {
    // a reused canvas still holds the last drawing, so it's cleared first
    pub(super) fn take_canvas(&mut self, width: u32, height: u32) -> Texture {
        let Some(canvas) = self.take(width, height, texture::CANVAS) else {
            return texture::canvas(&self.device, width, height);
        };

        self.clear(&canvas);

        canvas
    }

    // vello overwrites every pixel of it, so no clearing needed
    pub(super) fn take_scratch(&mut self, width: u32, height: u32) -> Texture {
        match self.take(width, height, texture::SCRATCH) {
            Some(scratch) => scratch,
            None => texture::scratch(&self.device, width, height),
        }
    }

    pub(super) fn give_back(&mut self, texture: Texture) {
        self.spare.push(texture);
    }

    pub(super) fn trim_cropped_spares(&mut self, width: u32, height: u32) {
        // Crop sizes can change every few frames. Keep recent allocations
        // within a budget without evicting the regular full-window surfaces.
        let mut remaining = 32 * 1024 * 1024;
        self.spare.reverse();
        self.spare.retain(|texture| {
            if texture.width() == width && texture.height() == height {
                return true;
            }
            let bytes = u64::from(texture.width()) * u64::from(texture.height()) * 4;
            if bytes > remaining {
                return false;
            }
            remaining -= bytes;
            true
        });
        self.spare.reverse();
    }

    fn take(&mut self, width: u32, height: u32, usage: TextureUsages) -> Option<Texture> {
        let fits = |texture: &Texture| {
            texture.width() == width && texture.height() == height && texture.usage() == usage
        };

        let index = self.spare.iter().position(fits)?;

        Some(self.spare.swap_remove(index))
    }

    fn clear(&self, canvas: &Texture) {
        let view = texture::view(canvas);

        let attachment = RenderPassColorAttachment {
            view: &view,
            depth_slice: None,
            resolve_target: None,
            ops: Operations {
                load: LoadOp::Clear(Color::TRANSPARENT),
                store: StoreOp::Store,
            },
        };

        let mut encoder = self.take_encoder();

        encoder.begin_render_pass(&RenderPassDescriptor {
            color_attachments: &[Some(attachment)],
            ..Default::default()
        });

        self.keep_encoder(encoder);
    }
}
