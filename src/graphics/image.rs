mod shrink;
mod soften;
mod svg;

use std::any::TypeId;
use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, mpsc};
use std::thread;

use png::{ColorType, Decoder, Transformations};
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

use crate::changes;

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

const JPEG_SIGNATURE: [u8; 3] = [0xFF, 0xD8, 0xFF];

// rgba pixels with plain, not premultiplied, alpha
pub struct Bitmap {
    width: u32,
    height: u32,

    // shared with the gpu, which draws from the same pixels instead of a copy
    pub pixels: Arc<Vec<u8>>,
}

impl Bitmap {
    // one clear pixel, for a texture slot that has to hold something
    pub fn empty() -> Self {
        Self {
            width: 1,
            height: 1,
            pixels: Arc::new(vec![0; 4]),
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }
}

/*
 * what a window waiting on an image counts as having read, so a finished
 * decode only draws the windows still missing a picture, not every window
 */
struct Decoded;

// a file, the size it is shrunk to cover (none for its own size), and how far it is blurred
type Key = (PathBuf, Option<(u32, u32)>, u32);

// every image asked for: none while it is still decoding, or when it could not be read
static LOADED: LazyLock<Mutex<Cache>> = LazyLock::new(|| Mutex::new(Cache::default()));
const THUMBNAIL_BYTES: usize = 32 * 1024 * 1024;

#[derive(Default)]
struct Cache {
    entries: HashMap<Key, Entry>,
    access: u64,
    thumbnail_bytes: usize,
}

struct Entry {
    bitmap: Option<Arc<Bitmap>>,
    used: u64,
}

impl Cache {
    fn trim(&mut self, budget: usize, just_loaded: Option<&Key>) {
        while self.thumbnail_bytes > budget {
            let oldest = self
                .entries
                .iter()
                .filter(|(key, entry)| {
                    key.1.is_some()
                        && Some(*key) != just_loaded
                        && entry
                            .bitmap
                            .as_ref()
                            .is_some_and(|image| Arc::strong_count(image) == 1)
                })
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone());
            let Some(oldest) = oldest else { break };
            if let Some(bitmap) = self.entries.remove(&oldest).and_then(|entry| entry.bitmap) {
                self.thumbnail_bytes -= bitmap.pixels.len();
            }
        }
    }
}

fn thumbnail_jobs() -> &'static mpsc::SyncSender<Key> {
    static JOBS: LazyLock<mpsc::SyncSender<Key>> = LazyLock::new(|| {
        let (sender, receiver) = mpsc::sync_channel(12);
        let receiver = Arc::new(Mutex::new(receiver));
        for _ in 0..2 {
            let receiver = receiver.clone();
            thread::spawn(move || {
                loop {
                    let job = receiver
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .recv();
                    let Ok(key) = job else { break };
                    decode(key);
                }
            });
        }
        sender
    });
    &JOBS
}

/*
 * decoding a large image takes long enough to drop frames, so it happens
 * on its own thread; until it is done this gives none and the image is
 * left out, then the window is woken to draw it
 */
pub fn load(path: &Path, cover: Option<(u32, u32)>, blur: u32) -> Option<Arc<Bitmap>> {
    let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);

    let key = (path.to_path_buf(), cover, blur);

    loaded.access += 1;
    let used = loaded.access;
    if let Some(entry) = loaded.entries.get_mut(&key) {
        entry.used = used;
        if entry.bitmap.is_none() {
            changes::note_read(TypeId::of::<Decoded>());
        }

        return entry.bitmap.clone();
    }

    changes::note_read(TypeId::of::<Decoded>());
    if cover.is_some() {
        // A completed job wakes windows waiting for thumbnails, including a
        // request that had to wait for space in the queue.
        if thumbnail_jobs().try_send(key.clone()).is_err() {
            return None;
        }
    } else {
        let path = key.clone();
        thread::spawn(move || decode(path));
    }
    loaded.entries.insert(key, Entry { bitmap: None, used });

    None
}

fn decode(key: Key) {
    let (path, cover, blur) = &key;

    // a broken file stays empty instead of taking the shell down
    let bitmap = read(path).map(|image| {
        // Keep and blur only the reduced copy.
        let image = match cover {
            Some((width, height)) => shrink::to_cover(image, *width, *height),
            None => image,
        };
        Arc::new(soften::soften(image, *blur))
    });
    {
        let mut cache = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
        let bytes = bitmap.as_ref().map_or(0, |image| image.pixels.len());
        if let Some(entry) = cache.entries.get_mut(&key) {
            entry.bitmap = bitmap;
            if cover.is_some() {
                cache.thumbnail_bytes += bytes;
            }
        }
        cache.trim(THUMBNAIL_BYTES, Some(&key));
    }

    changes::mark(TypeId::of::<Decoded>());
}

/*
 * Frees a full-size image no window shows anymore. Reuse small copies
 * while there is room in the thumbnail cache.
 */
pub fn forget(image: Arc<Bitmap>) {
    let mut cache = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
    cache.entries.retain(|(_, cover, _), entry| {
        cover.is_some()
            || !entry
                .bitmap
                .as_ref()
                .is_some_and(|kept| Arc::ptr_eq(kept, &image))
    });
    drop(image);
    cache.trim(THUMBNAIL_BYTES, None);
}

pub(crate) fn from_rgb(width: u32, height: u32, pixels: &[u8]) -> Option<Bitmap> {
    if width == 0
        || height == 0
        || (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(3)?
            != pixels.len()
    {
        return None;
    }
    Some(Bitmap {
        width,
        height,
        pixels: Arc::new(expand(pixels, ColorType::Rgb)),
    })
}

// none for a file that can't be read or decoded, like one still being written
pub fn read(path: &Path) -> Option<Bitmap> {
    let bytes = std::fs::read(path).ok()?;

    // the file's first bytes say its format, whatever its name ends in
    if bytes.starts_with(&PNG_SIGNATURE) {
        return decode_png(&bytes);
    }

    if bytes.starts_with(&JPEG_SIGNATURE) {
        return decode_jpeg(&bytes);
    }

    if path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("svg"))
    {
        return svg::rasterize(&bytes);
    }

    // only png, jpeg and svg are supported
    None
}

pub(crate) fn blurred_png(bytes: &[u8], radius: u32) -> Option<Bitmap> {
    decode_png(bytes).map(|bitmap| soften::soften(bitmap, radius))
}

fn decode_png(bytes: &[u8]) -> Option<Bitmap> {
    let mut decoder = Decoder::new(Cursor::new(bytes));

    // palettes, tiny bit depths and 16 bit samples all turn into plain 8 bit channels
    decoder.set_transformations(Transformations::normalize_to_color8());

    let mut reader = decoder.read_info().ok()?;

    let size = reader.output_buffer_size()?;

    let mut pixels = vec![0; size];

    let frame = reader.next_frame(&mut pixels).ok()?;

    pixels.truncate(frame.buffer_size());

    let bitmap = Bitmap {
        width: frame.width,
        height: frame.height,
        pixels: Arc::new(expand(&pixels, frame.color_type)),
    };

    Some(bitmap)
}

// fills in the channels a png left out, so every pixel is red, green, blue, alpha
fn expand(pixels: &[u8], color_type: ColorType) -> Vec<u8> {
    match color_type {
        ColorType::Rgba => pixels.to_vec(),

        ColorType::Rgb => pixels
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2], 255])
            .collect(),

        ColorType::GrayscaleAlpha => pixels
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|pixel| [pixel[0], pixel[0], pixel[0], pixel[1]])
            .collect(),

        ColorType::Grayscale => pixels
            .iter()
            .flat_map(|&gray| [gray, gray, gray, 255])
            .collect(),

        ColorType::Indexed => panic!("failed to decode png: palette was not expanded"),
    }
}

fn decode_jpeg(bytes: &[u8]) -> Option<Bitmap> {
    // a bitmap has four channels, jpeg only stores three
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);

    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);

    let pixels = decoder.decode().ok()?;

    let info = decoder.info()?;

    let bitmap = Bitmap {
        width: u32::from(info.width),
        height: u32::from(info.height),
        pixels: Arc::new(pixels),
    };

    Some(bitmap)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnail_budget_evicts_old_unused_images_first() {
        let mut cache = Cache::default();
        let key = |name: &str| (PathBuf::from(name), Some((1, 1)), 0);
        let visible = Arc::new(Bitmap::empty());
        for (name, used, bitmap) in [
            ("visible", 0, visible.clone()),
            ("old", 1, Arc::new(Bitmap::empty())),
            ("recent", 2, Arc::new(Bitmap::empty())),
        ] {
            cache.thumbnail_bytes += bitmap.pixels.len();
            cache.entries.insert(
                key(name),
                Entry {
                    bitmap: Some(bitmap),
                    used,
                },
            );
        }

        cache.trim(8, None);
        assert_eq!(cache.thumbnail_bytes, 8);
        assert!(cache.entries.contains_key(&key("visible")));
        assert!(cache.entries.contains_key(&key("recent")));
        assert!(!cache.entries.contains_key(&key("old")));
    }

    #[test]
    fn rgb_buffers_expand_to_opaque_rgba_after_size_validation() {
        let bitmap = from_rgb(2, 1, &[4, 5, 6, 7, 8, 9]).unwrap();
        assert_eq!(bitmap.pixels.as_slice(), &[4, 5, 6, 255, 7, 8, 9, 255]);
        assert!(from_rgb(2, 1, &[4, 5, 6]).is_none());
    }
}
