use std::sync::{Arc, Mutex};

use crate::paint::premultiply;
use crate::scene::ImageId;
use crate::surface::lock;

/// An image una holds for the app, from `Ui::load_image`. Clones share
/// one image, which una frees when the last clone drops.
#[derive(Clone)]
pub struct Image(Arc<Held>);

struct Held {
    id: ImageId,
    width: u32,
    height: u32,

    /// The queue `Images::take_dropped` reads.
    dropped: Arc<Mutex<Vec<ImageId>>>,
}

impl Drop for Held {
    fn drop(&mut self) {
        lock(&self.dropped).push(self.id);
    }
}

impl Image {
    pub fn width(&self) -> u32 {
        self.0.width
    }

    pub fn height(&self) -> u32 {
        self.0.height
    }

    pub(crate) fn id(&self) -> ImageId {
        self.0.id
    }
}

/// Pixels loaded for the painter to upload.
pub(crate) struct Load {
    pub id: ImageId,
    pub width: u32,
    pub height: u32,

    /// RGBA with alpha premultiplied.
    pub pixels: Vec<u8>,
}

/// The images loaded and dropped since the loop last passed them to the
/// painter.
#[derive(Default)]
pub(crate) struct Images {
    next: u32,
    loaded: Vec<Load>,
    dropped: Arc<Mutex<Vec<ImageId>>>,
}

impl Images {
    /// # Panics
    ///
    /// When `rgba` is not four bytes per pixel.
    pub fn load(&mut self, width: u32, height: u32, rgba: &[u8]) -> Image {
        assert_eq!(rgba.len(), width as usize * height as usize * 4);
        let id = ImageId(self.next);
        self.next += 1;
        self.loaded.push(Load {
            id,
            width,
            height,
            pixels: premultiply(rgba),
        });
        Image(Arc::new(Held {
            id,
            width,
            height,
            dropped: self.dropped.clone(),
        }))
    }

    pub fn take_loaded(&mut self) -> Vec<Load> {
        std::mem::take(&mut self.loaded)
    }

    pub fn take_dropped(&self) -> Vec<ImageId> {
        std::mem::take(&mut *lock(&self.dropped))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_load_queues_its_pixels_premultiplied_under_a_new_id() {
        let mut images = Images::default();
        let first = images.load(1, 1, &[255, 255, 255, 255]);
        let second = images.load(2, 1, &[255, 0, 100, 128, 0, 0, 0, 0]);
        assert_ne!(first.id(), second.id());
        assert_eq!((second.width(), second.height()), (2, 1));
        let loaded = images.take_loaded();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[1].id, second.id());
        assert_eq!(loaded[1].pixels, [128, 0, 50, 128, 0, 0, 0, 0]);
        assert!(images.take_loaded().is_empty());
    }

    #[test]
    fn dropping_the_last_handle_queues_the_image_and_a_clone_keeps_it() {
        let mut images = Images::default();
        let image = images.load(1, 1, &[0; 4]);
        let id = image.id();
        let clone = image.clone();
        drop(image);
        assert!(images.take_dropped().is_empty());
        drop(clone);
        assert_eq!(images.take_dropped(), [id]);
        assert!(images.take_dropped().is_empty());
    }

    #[test]
    #[should_panic]
    fn a_load_with_too_few_bytes_panics() {
        Images::default().load(2, 2, &[0; 12]);
    }
}
