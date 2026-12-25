//! SVG and PDF pictures, which are lines and letters, as pixels: a terminal
//! shows nothing else. Of a PDF, the first page.

use std::path::Path;

use image::{DynamicImage, RgbaImage};

/// Pixels across: as many as a wide window has columns to show them.
const WIDE: f32 = 1600.0;
/// Pixels down, for one that is very tall.
const TALL: f32 = 3200.0;
/// Larger files are not read.
const LARGEST: u64 = 100 << 20;

/// A picture drawn.
pub struct Drawing {
    pub image: DynamicImage,
    /// The width it asks for, in pixels of 1/96 inch.
    pub width: f32,
}

/// Whether `path` is named as a picture drawn here.
pub fn is_drawing(path: &Path) -> bool {
    has_extension(path, "svg") || has_extension(path, "pdf")
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(extension))
}

/// The picture at `path`, or None when it cannot be drawn.
pub fn read(path: &Path) -> Option<Drawing> {
    if path.metadata().ok()?.len() > LARGEST {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let draw = match has_extension(path, "pdf") {
        true => pdf,
        false => svg,
    };
    // On a thread of its own: a damaged file must not end wodu.
    std::thread::scope(|s| {
        std::thread::Builder::new()
            .stack_size(32 << 20)
            .spawn_scoped(s, || draw(bytes))
            .ok()?
            .join()
            .ok()?
    })
}

/// How much larger than it asks for something is drawn.
fn scale(width: f32, height: f32) -> Option<f32> {
    let scale = (WIDE / width).min(TALL / height);
    (width > 0.0 && height > 0.0 && scale.is_finite() && scale > 0.0).then_some(scale)
}

fn svg(bytes: Vec<u8>) -> Option<Drawing> {
    use resvg::{tiny_skia, usvg};
    // The computer's fonts are only read when there are words.
    let fonts = usvg::FontdbResolver::system();
    let resolvers = usvg::Resolvers {
        font: &fonts,
        ..usvg::Resolvers::default()
    };
    let tree = usvg::Tree::from_data(&bytes, &usvg::Options::default(), &resolvers).ok()?;
    let size = tree.size();
    let scale = scale(size.width(), size.height())?;
    let pixels = |side: f32| ((side * scale).round() as u32).max(1);
    let mut pixmap = tiny_skia::Pixmap::new(pixels(size.width()), pixels(size.height()))?;
    let larger = tiny_skia::Transform::from_scale(scale, scale);
    resvg::render(&tree, larger, &mut pixmap.as_mut());
    let (width, height) = (pixmap.width(), pixmap.height());
    let image = RgbaImage::from_raw(width, height, pixmap.take_demultiplied())?;
    Some(Drawing {
        image: DynamicImage::ImageRgba8(image),
        width: size.width(),
    })
}

fn pdf(bytes: Vec<u8>) -> Option<Drawing> {
    use hayro::vello_cpu::color::palette::css::WHITE;
    let pdf = hayro::hayro_syntax::Pdf::new(bytes).ok()?;
    let page = pdf.pages().first()?;
    let (width, height) = page.render_dimensions();
    let scale = scale(width, height)?;
    let pixmap = hayro::render(
        page,
        &hayro::RenderCache::new(),
        &hayro::hayro_interpret::InterpreterSettings::default(),
        &hayro::RenderSettings::default(),
        &hayro::PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
        },
    );
    let (wide, high) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
    // On white, so there is no transparency to undo.
    let pixels = pixmap
        .data()
        .iter()
        .flat_map(|p| [p.r, p.g, p.b, 255])
        .collect();
    Some(Drawing {
        image: DynamicImage::ImageRgba8(RgbaImage::from_raw(wide, high, pixels)?),
        // A point is 1/72 inch.
        width: width * 96.0 / 72.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(name: &str, bytes: &[u8]) -> Option<Drawing> {
        let name = format!("wodu_vector_{}_{name}", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, bytes).unwrap();
        let drawing = read(&path);
        let _ = std::fs::remove_file(&path);
        drawing
    }

    #[test]
    fn an_svg_is_drawn_larger_than_it_asks_for() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40"><rect width="40" height="40" fill="#ff0000"/></svg>"##;
        let d = drawn("a.svg", svg).unwrap();
        assert_eq!(
            (d.image.width(), d.image.height(), d.width),
            (1600, 800, 80.0)
        );
        let image = d.image.to_rgba8();
        assert_eq!(image.get_pixel(100, 400).0, [255, 0, 0, 255]);
        assert_eq!(image.get_pixel(1500, 400).0[3], 0, "nothing there");
    }

    #[test]
    fn a_pdf_shows_its_first_page() {
        // The left half blue; readers mend a file without a table of contents.
        let page = "0 0 1 rg 0 0 72 72 re f";
        let pdf = format!(
            "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n\
             2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n\
             3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 144 72]/Contents 4 0 R>>endobj\n\
             4 0 obj<</Length {}>>stream\n{page}\nendstream endobj\n\
             trailer<</Root 1 0 R>>\n",
            page.len()
        );
        let d = drawn("a.pdf", pdf.as_bytes()).unwrap();
        assert_eq!(
            (d.image.width(), d.image.height(), d.width),
            (1600, 800, 192.0)
        );
        let image = d.image.to_rgba8();
        assert_eq!(image.get_pixel(100, 400).0, [0, 0, 255, 255]);
        assert_eq!(image.get_pixel(1500, 400).0, [255; 4]);
    }

    #[test]
    fn what_cannot_be_drawn_is_no_picture() {
        assert!(drawn("b.svg", b"not a drawing").is_none());
        assert!(drawn("b.pdf", b"%PDF-1.4 nothing").is_none());
        let flat = br#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="0"/>"#;
        assert!(drawn("c.svg", flat).is_none());
        assert!(read(Path::new("/nowhere/a.svg")).is_none());
        // Very tall, but not very many pixels.
        let tall = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10000"/>"#;
        assert!(drawn("d.svg", tall).unwrap().image.height() <= TALL as u32);
    }
}
