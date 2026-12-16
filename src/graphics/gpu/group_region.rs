use crate::graphics::Area;
use crate::graphics::renderer::Command;

use super::quads::Clips;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Region {
    pub origin: [u32; 2],
    pub size: [u32; 2],
}

impl Region {
    pub fn clipped_group(
        commands: &[Command],
        clips: Clips,
        width: u32,
        height: u32,
    ) -> Option<Self> {
        let mut bounds = Area::new(0.0, 0.0, width as f32, height as f32);
        // Include the antialiasing fringe outside a clip's geometric bounds.
        let pad = |area: Area| {
            Area::new(
                area.x - 1.0,
                area.y - 1.0,
                area.width + 2.0,
                area.height + 2.0,
            )
        };
        for clip in [clips.outer, clips.inner].into_iter().flatten() {
            bounds = bounds.intersect(pad(clip.area));
        }
        if let [
            Command::Clip {
                area, transform, ..
            },
        ] = commands
        {
            let right = area.x + area.width;
            let bottom = area.y + area.height;
            let corners = [
                transform.map(area.x, area.y),
                transform.map(right, area.y),
                transform.map(area.x, bottom),
                transform.map(right, bottom),
            ];
            let left = corners
                .iter()
                .map(|point| point.0)
                .fold(f32::INFINITY, f32::min);
            let top = corners
                .iter()
                .map(|point| point.1)
                .fold(f32::INFINITY, f32::min);
            let right = corners
                .iter()
                .map(|point| point.0)
                .fold(f32::NEG_INFINITY, f32::max);
            let bottom = corners
                .iter()
                .map(|point| point.1)
                .fold(f32::NEG_INFINITY, f32::max);
            bounds = bounds.intersect(pad(Area::new(left, top, right - left, bottom - top)));
        }

        if bounds.width == 0.0 || bounds.height == 0.0 {
            return Some(Self {
                origin: [0, 0],
                size: [0, 0],
            });
        }
        // Pixel-aligned origins preserve sampling. Round outward in blocks so
        // the pool can reuse textures as a panel changes position or size.
        const BLOCK: u32 = 64;
        let start = |edge: f32| edge.floor() as u32 / BLOCK * BLOCK;
        let end = |edge: f32, limit| ((edge.ceil() as u32).div_ceil(BLOCK) * BLOCK).min(limit);
        let x = start(bounds.x);
        let y = start(bounds.y);
        let size = [
            end(bounds.x + bounds.width, width) - x,
            end(bounds.y + bounds.height, height) - y,
        ];
        (size != [width, height]).then_some(Self {
            origin: [x, y],
            size,
        })
    }

    pub fn localize(&self, commands: &mut [Command], clips: &mut Clips) {
        let [x, y] = self.origin.map(|edge| edge as f32);
        if x == 0.0 && y == 0.0 {
            return;
        }
        for clip in [&mut clips.outer, &mut clips.inner].into_iter().flatten() {
            clip.area.x -= x;
            clip.area.y -= y;
        }
        localize_commands(commands, x, y);
    }
}

fn localize_commands(commands: &mut [Command], x: f32, y: f32) {
    for command in commands {
        let transform = match command {
            Command::Glyph { transform, .. }
            | Command::Rectangle { transform, .. }
            | Command::Border { transform, .. }
            | Command::Fill { transform, .. }
            | Command::Gradient { transform, .. }
            | Command::Stroke { transform, .. }
            | Command::Shadow { transform, .. }
            | Command::InnerShadow { transform, .. } => transform,
            Command::Image {
                transform,
                clip_transform,
                ..
            } => {
                clip_transform.tx -= x;
                clip_transform.ty -= y;
                transform
            }
            Command::Clip {
                transform,
                commands,
                ..
            } => {
                localize_commands(commands, x, y);
                transform
            }
            Command::Group { commands, .. } => {
                localize_commands(commands, x, y);
                continue;
            }
            Command::Blur { .. } | Command::Cut { .. } | Command::Shader { .. } => {
                unreachable!("groups with canvas effects use the full canvas");
            }
        };
        transform.tx -= x;
        transform.ty -= y;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::{Color, Corners, Transform};

    #[test]
    fn a_transformed_clip_keeps_fractional_coordinates_on_a_smaller_canvas() {
        let mut commands = [Command::Clip {
            area: Area::new(0.0, 0.0, 100.0, 60.0),
            radius: Corners::default(),
            transform: Transform::from_row(1.0, 0.0, 0.1, 1.0, 140.25, 225.5),
            commands: vec![Command::Rectangle {
                area: Area::new(0.0, 0.0, 100.0, 60.0),
                radius: Corners::default(),
                transform: Transform::from_translate(140.25, 225.5),
                color: Color::WHITE,
            }],
        }];
        let mut clips = Clips::default();
        let region = Region::clipped_group(&commands, clips, 1920, 1200).unwrap();
        assert_eq!(
            region,
            Region {
                origin: [128, 192],
                size: [128, 128]
            }
        );
        region.localize(&mut commands, &mut clips);
        let Command::Clip {
            transform,
            commands,
            ..
        } = &commands[0]
        else {
            panic!("expected the clip");
        };
        assert_eq!(transform.tx, 12.25);
        assert_eq!(transform.ty, 33.5);
        assert_eq!(transform.kx, 0.1);
        let Command::Rectangle { transform, .. } = &commands[0] else {
            panic!("expected the clipped rectangle");
        };
        assert_eq!(transform.tx, 12.25);
        assert_eq!(transform.ty, 33.5);
    }
}
