//! Figures: decoded images, their size in rows, and protocols scaled to the
//! text column so a figure can be cropped at the window edge instead of being
//! squashed to fit.

use std::collections::HashMap;
use std::path::Path;

use image::{imageops::FilterType, DynamicImage};
use ratatui::Frame;
use ratatui_image::{
    picker::{Picker, ProtocolType},
    protocol::StatefulProtocol,
    CropOptions, Resize, StatefulImage,
};

use crate::document::{Document, DocumentElement};
use crate::layout::{DocLayout, FigureRef};
use crate::mermaid::{self, picture::Paper};
use crate::theme::Background;
use crate::vector;
use crate::widgets::FigureSlot;

/// Wider images are scaled down on load; a terminal column is never sharper.
const MAX_PIXELS_WIDE: u32 = 1600;
/// The words in a diagram are small.
const DIAGRAM_PIXELS_WIDE: u32 = 3600;
/// Units of a diagram for a column: its words are as large as the text.
const DIAGRAM_COLUMN: u32 = 9;

/// The same for an SVG or PDF picture, in pixels of 1/96 inch.
const DRAWING_COLUMN: f32 = 8.0;

struct Figure {
    image: DynamicImage,
    /// Terminal rows per column of width (keeps the picture's aspect ratio).
    aspect: f32,
    /// Columns it is drawn over at most: a small picture in a Markdown file
    /// is not blown up.
    most: Option<u16>,
    /// Whether the page shows through; its colours are then multiplied by
    /// their opacity, so that scaling does not darken the edges.
    clear: bool,
    /// Scaled to so many pixels.
    drawn: Option<((u32, u32), StatefulProtocol)>,
}

#[derive(Default)]
pub struct Figures {
    picker: Option<Picker>,
    /// Those that are elements of their own, by element index.
    figures: HashMap<usize, Figure>,
    /// Those in table cells, by element index and number in the table.
    in_cells: HashMap<(usize, usize), Figure>,
    /// What the diagrams, if there are any, were drawn for.
    page: Option<Background>,
}

/// How this terminal draws pictures. Asks the terminal, so only the thread
/// that reads its input may call it.
pub fn terminal_picker() -> Picker {
    #[cfg(unix)]
    {
        Picker::from_query_stdio().unwrap_or_else(|_| Picker::halfblocks())
    }
    #[cfg(not(unix))]
    {
        Picker::halfblocks()
    }
}

/// Rows a figure may take: the window minus room for its caption.
pub fn tallest(window_rows: u16) -> u16 {
    window_rows.saturating_sub(3).max(3)
}

impl Figures {
    /// Decode every extracted figure, to be drawn as `picker` says on `page`.
    /// Does not touch the terminal.
    pub fn decode(document: &Document, picker: Picker, page: Background) -> Self {
        let cell = picker.font_size();
        let (cell_w, cell_h) = (cell.width, cell.height);
        let cell_ratio = if cell_w > 0 && cell_h > 0 {
            cell_w as f32 / cell_h as f32
        } else {
            0.5
        };

        let load = |path: &Path, width: Option<u32>, widest: u32, clear: bool| {
            // A drawing has no pixels of its own: it is as wide as its words
            // ask for.
            let mut drawn = None;
            let mut image = match vector::is_drawing(path) {
                true => {
                    let drawing = vector::read(path)?;
                    drawn = Some(drawing.width / DRAWING_COLUMN);
                    drawing.image
                }
                false => super::colour::read(path)?,
            };
            let clear = clear && image.color().has_alpha();
            if clear {
                image = multiplied(&image);
            }
            if image.width() > widest {
                image = image.resize(widest, u32::MAX, FilterType::Triangle);
            }
            if image.color().has_alpha() && !clear {
                image = on_white(&image);
            }
            let (w, h) = (image.width().max(1), image.height().max(1));
            Some(Figure {
                aspect: h as f32 / w as f32 * cell_ratio,
                most: width
                    .map(|px| {
                        let cell = u32::from(cell_w.max(1));
                        px.div_ceil(cell).clamp(1, u32::from(u16::MAX)) as u16
                    })
                    .or(drawn.map(|cols| cols.ceil().max(1.0) as u16)),
                image,
                clear,
                drawn: None,
            })
        };
        let read = |path: &Path, width| load(path, width, MAX_PIXELS_WIDE, false);
        let mut figures = HashMap::new();
        // Made of blocks, no word in a diagram could be read.
        let paper = match picker.protocol_type() {
            ProtocolType::Halfblocks => None,
            // Sixel knows no transparency.
            ProtocolType::Sixel => Some(Paper::White),
            ProtocolType::Kitty | ProtocolType::Iterm2 => Some(Paper::Page(page)),
        };
        let (at, sources) = diagrams(document);
        if let Some(paper) = paper {
            let paths = mermaid::picture::pictures(&sources, paper);
            for (index, path) in at.iter().zip(paths) {
                let figure = path.and_then(|p| {
                    let (px, _) = image::image_dimensions(&p).ok()?;
                    let mut figure = load(&p, None, DIAGRAM_PIXELS_WIDE, true)?;
                    let cols = px.div_ceil(DIAGRAM_COLUMN * mermaid::picture::SCALE);
                    figure.most = Some(cols.clamp(1, u32::from(u16::MAX)) as u16);
                    Some(figure)
                });
                figures.extend(figure.map(|f| (*index, f)));
            }
        }
        let mut in_cells = HashMap::new();
        for (index, element) in document.elements.iter().enumerate() {
            match element {
                DocumentElement::Image {
                    image_path: Some(path),
                    width,
                    ..
                } => figures.extend(read(path, *width).map(|f| (index, f))),
                DocumentElement::Table { table } => {
                    let paths = table.pictures().map(|p| p.image_path.as_deref());
                    for (nth, path) in paths.enumerate() {
                        let figure = path.and_then(|p| read(p, None));
                        in_cells.extend(figure.map(|f| ((index, nth), f)));
                    }
                }
                _ => {}
            }
        }
        Self {
            picker: Some(picker),
            figures,
            in_cells,
            page: (!at.is_empty()).then_some(page),
        }
    }

    /// The figures were decoded (images were on at some point).
    pub fn is_loaded(&self) -> bool {
        self.picker.is_some()
    }

    /// Whether they can be shown on `page`: diagrams are drawn for a light or
    /// a dark one.
    pub fn suit(&self, page: Background) -> bool {
        self.page.is_none_or(|p| p == page)
    }

    /// Rows for each figure drawn `cols` wide: its true aspect, but at least 3
    /// and no taller than the window minus room for its caption.
    pub fn rows(&self, cols: u16, window_rows: u16) -> HashMap<usize, u16> {
        let max_rows = tallest(window_rows);
        self.figures
            .iter()
            .map(|(&index, f)| {
                let cols = f.most.map_or(cols, |most| most.min(cols));
                let rows = (cols as f32 * f.aspect).round() as u16;
                // An icon may be a row or two; a figure is at least three.
                let least = if f.most.is_some() { 1 } else { 3 };
                (index, rows.clamp(least, max_rows))
            })
            .collect()
    }

    /// Rows for each column of the pictures in table cells.
    pub fn in_cells(&self) -> HashMap<(usize, usize), f32> {
        self.in_cells.iter().map(|(&k, f)| (k, f.aspect)).collect()
    }

    fn get(&mut self, f: &FigureRef) -> Option<&mut Figure> {
        match self.figures.get_mut(&f.element) {
            Some(figure) => Some(figure),
            None => self.in_cells.get_mut(&(f.element, f.nth)),
        }
    }

    /// Scale each figure to exactly the cells it occupies in `layout`.
    pub fn fit(&mut self, layout: &DocLayout) {
        let Some(picker) = self.picker.clone() else {
            return;
        };
        let cell = picker.font_size();
        let (cell_w, cell_h) = (cell.width, cell.height);
        let (cell_w, cell_h) = (u32::from(cell_w.max(1)), u32::from(cell_h.max(1)));
        for f in &layout.figures {
            if let Some(fig) = self.get(f) {
                let cols = fig.most.map_or(f.cols, |m| m.min(f.cols));
                let (w, h) = (u32::from(cols) * cell_w, u32::from(f.rows) * cell_h);
                if fig.drawn.as_ref().is_some_and(|(size, _)| *size == (w, h)) {
                    continue;
                }
                let mut scaled = fig.image.resize(w, h, FilterType::Triangle);
                if fig.clear {
                    scaled = divided(&scaled);
                }
                fig.drawn = Some(((w, h), picker.new_resize_protocol(scaled)));
            }
        }
    }

    /// Draw the figures in their slots, cut at the window edge.
    pub fn draw(&mut self, frame: &mut Frame, layout: &DocLayout, slots: &[FigureSlot]) {
        for slot in slots {
            let Some(f) = layout.figures.get(slot.figure) else {
                continue;
            };
            let Some((_, protocol)) = self.get(f).and_then(|fig| fig.drawn.as_mut()) else {
                continue;
            };
            let widget = StatefulImage::new().resize(Resize::Crop(Some(CropOptions {
                clip_top: slot.clip_top,
                clip_left: false,
            })));
            frame.render_stateful_widget(widget, slot.area, protocol);
        }
    }
}

/// `image` with its colours multiplied by their opacity.
fn multiplied(image: &DynamicImage) -> DynamicImage {
    by_opacity(image, |c, a| c * a / 255)
}

/// The other way.
fn divided(image: &DynamicImage) -> DynamicImage {
    by_opacity(image, |c, a| (c * 255).checked_div(a).unwrap_or(0))
}

fn by_opacity(image: &DynamicImage, change: impl Fn(u32, u32) -> u32) -> DynamicImage {
    let mut rgba = image.to_rgba8();
    for p in rgba.pixels_mut() {
        let a = u32::from(p[3]);
        for c in 0..3 {
            p[c] = change(u32::from(p[c]), a).min(255) as u8;
        }
    }
    DynamicImage::ImageRgba8(rgba)
}

/// The Mermaid diagrams of `document` and their element indices.
fn diagrams(document: &Document) -> (Vec<usize>, Vec<&str>) {
    let elements = document.elements.iter().enumerate();
    elements
        .filter_map(|(i, e)| match e {
            DocumentElement::CodeBlock { text, language, .. }
                if mermaid::is_mermaid(language.as_deref()) =>
            {
                Some((i, text.as_str()))
            }
            _ => None,
        })
        .unzip()
}

/// Word shows figures on a white page: flatten transparency onto white so
/// black line art stays visible in a dark terminal.
fn on_white(image: &DynamicImage) -> DynamicImage {
    let mut rgba = image.to_rgba8();
    for p in rgba.pixels_mut() {
        let a = u16::from(p[3]);
        for c in 0..3 {
            p[c] = ((u16::from(p[c]) * a + 255 * (255 - a)) / 255) as u8;
        }
        p[3] = 255;
    }
    DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(rgba).to_rgb8())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    #[test]
    fn clear_edges_keep_their_colour() {
        let mut img = RgbaImage::new(2, 1);
        img.put_pixel(1, 0, Rgba([240, 200, 40, 255]));
        let image = multiplied(&DynamicImage::ImageRgba8(img));
        let half = image.resize_exact(1, 1, FilterType::Triangle);
        let p = divided(&half).to_rgba8().get_pixel(0, 0).0;
        assert!(p[3] > 100 && p[3] < 150, "{p:?}");
        assert!(p[0] >= 238 && p[1] >= 198 && p[2] <= 42, "{p:?}");
    }

    #[test]
    fn transparency_becomes_white() {
        let mut img = RgbaImage::new(2, 1);
        img.put_pixel(0, 0, Rgba([0, 0, 0, 0]));
        img.put_pixel(1, 0, Rgba([0, 0, 0, 255]));
        let out = on_white(&DynamicImage::ImageRgba8(img)).to_rgb8();
        assert_eq!(out.get_pixel(0, 0).0, [255, 255, 255]);
        assert_eq!(out.get_pixel(1, 0).0, [0, 0, 0]);
    }
}
