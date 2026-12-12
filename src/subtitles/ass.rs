//! Render the original ASS script over the video, including its positioning and timing.
//! Keep the video on its native surface: only the changed subtitle region needs an upload.

use libass::{Change, DefaultFontProvider, Layer, Library, Renderer};
use rune::Pixels;

pub struct Ass {
    renderer: Renderer,
    track: libass::Track,
    frame: Option<u64>,
    storage: [u32; 2],
    canvas: [i32; 2],
    origin: Option<[i32; 2]>,
    pixels: Pixels,
    scratch: Vec<u8>,
}

impl Ass {
    /// Parsing, font discovery and loading attachments all run on the subtitle worker.
    pub fn new(script: &str, fonts: impl Iterator<Item = Vec<u8>>) -> libass::Result<Self> {
        let mut library = Library::new()?;
        library.set_extract_fonts(true);
        // libass keeps a copy of every attachment. Bound the total per track as well
        // as the individual HTTP responses and fall back to installed fonts.
        let mut budget = 64 * 1024 * 1024_usize;
        for (i, bytes) in fonts.enumerate() {
            let Some(left) = budget.checked_sub(bytes.len()) else {
                break;
            };
            budget = left;
            library.add_font(&format!("attachment-{i}"), &bytes);
        }
        let track = library.new_track_from_memory(script.as_bytes(), "UTF-8")?;
        let mut renderer = Renderer::new(&mut library)?;
        renderer.set_fonts(None, "Arial", DefaultFontProvider::Autodetect, None, true);
        Ok(Self {
            renderer,
            track,
            frame: None,
            storage: [0; 2],
            canvas: [0; 2],
            origin: None,
            pixels: Pixels::new(),
            scratch: Vec::new(),
        })
    }

    /// Advance once per presented picture. A paused seek has a new frame but no running clock.
    pub fn update(&mut self, id: u64, size: [u32; 2], seconds: f64) -> bool {
        if self.frame == Some(id) {
            return false;
        }
        self.frame = Some(id);
        if size != self.storage {
            self.storage = size;
            // Bound the overlay even for 8K, but scale blur and borders from the source.
            let scale = 1920.0 / f64::from(size[0].max(size[1]).max(1));
            self.canvas = size.map(|n| (f64::from(n) * scale).round().max(1.0) as i32);
            self.renderer.set_frame_size(self.canvas[0], self.canvas[1]);
            let [width, height] = size.map(|n| i32::try_from(n).unwrap_or(i32::MAX));
            self.renderer.set_storage_size(width, height);
        }
        let canvas = self.canvas;
        let (images, change) = self
            .renderer
            .render_frame(&mut self.track, (seconds * 1000.0).round() as i64);
        if change == Change::None {
            return false;
        }
        let layers: Vec<_> = images
            .into_iter()
            .flatten()
            .filter(|l| {
                l.width > 0
                    && l.height > 0
                    && l.x >= 0
                    && l.y >= 0
                    && l.width <= canvas[0] - l.x
                    && l.height <= canvas[1] - l.y
            })
            .collect();
        if layers.is_empty() {
            return self.origin.take().is_some();
        }
        let [mut x, mut y] = canvas;
        let (mut right, mut bottom) = (0, 0);
        for layer in &layers {
            x = x.min(layer.x);
            y = y.min(layer.y);
            right = right.max(layer.x + layer.width);
            bottom = bottom.max(layer.y + layer.height);
        }
        let (width, height) = ((right - x) as u32, (bottom - y) as u32);
        let mut rgba = std::mem::take(&mut self.scratch);
        rgba.clear();
        rgba.resize((width * height * 4) as usize, 0);
        for layer in layers {
            blend(&mut rgba, width as usize, [x, y], &layer);
        }
        self.scratch = self.pixels.replace(width, height, rgba);
        self.origin = Some([x, y]);
        true
    }

    /// Map the cropped subtitle region into the same centred, letterboxed rect as the video.
    pub fn overlay(&self, width: f32, height: f32) -> Option<(&Pixels, [f32; 4])> {
        let [x, y] = self.origin?;
        let [w, h] = self.canvas.map(|n| n as f32);
        let scale = (width / w).min(height / h);
        let (pw, ph) = self.pixels.size();
        Some((
            &self.pixels,
            [
                w.mul_add(-0.5, x as f32).mul_add(scale, width * 0.5),
                h.mul_add(-0.5, y as f32).mul_add(scale, height * 0.5),
                pw as f32 * scale,
                ph as f32 * scale,
            ],
        ))
    }
}

/// libass supplies ordered coverage masks with RRGGBBTT colours (255 = transparent).
/// Rune takes straight-alpha RGBA, so include the previous alpha when blending outlines.
fn blend(rgba: &mut [u8], stride: usize, [x, y]: [i32; 2], layer: &Layer) {
    let [red, green, blue, transparency] = layer.color.to_be_bytes();
    let opacity = u32::from(255 - transparency);
    let offset = (layer.y - y) as usize * stride + (layer.x - x) as usize;
    for (row, mask) in layer.bitmap.chunks_exact(layer.width as usize).enumerate() {
        let pixels = &mut rgba[(offset + row * stride) * 4..];
        for (dst, &coverage) in pixels.as_chunks_mut::<4>().0.iter_mut().zip(mask) {
            let alpha = (u32::from(coverage) * opacity + 127) / 255;
            if alpha == 0 {
                continue;
            }
            let under = (u32::from(dst[3]) * (255 - alpha) + 127) / 255;
            let total = alpha + under;
            for (out, src) in dst.iter_mut().zip([red, green, blue]) {
                *out =
                    ((u32::from(src) * alpha + u32::from(*out) * under + total / 2) / total) as u8;
            }
            dst[3] = total as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Ass;

    #[test]
    fn a_moving_drawing_follows_the_presented_frame_in_a_letterboxed_video() {
        // A red vector square needs no particular system font or font metrics.
        let script = r"[Script Info]
ScriptType: v4.00+
PlayResX: 640
PlayResY: 360
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,24,&H000000FF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,7,0,0,0,1
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:04.00,Default,,0,0,0,,{\move(100,50,500,50)\p1}m 0 0 l 20 0 20 20 0 20";
        let mut ass = Ass::new(script, std::iter::empty()).unwrap();
        let size = [1280, 720];
        assert!(ass.update(1, size, 1.0));
        let (pixels, first) = ass.overlay(640.0, 480.0).unwrap();
        assert!((first[0] - 200.0).abs() < 2.0);
        assert!((first[1] - 110.0).abs() < 2.0);
        assert!(
            pixels
                .to_rgba()
                .unwrap()
                .2
                .as_chunks::<4>()
                .0
                .contains(&[255, 0, 0, 255])
        );
        assert!(
            !ass.update(1, size, 3.0),
            "the held picture keeps its subtitle"
        );
        assert!(ass.update(2, size, 3.0));
        assert!((ass.overlay(640.0, 480.0).unwrap().1[0] - 400.0).abs() < 2.0);
        assert!(ass.update(3, size, 4.0));
        assert!(ass.overlay(640.0, 480.0).is_none());
    }
}
