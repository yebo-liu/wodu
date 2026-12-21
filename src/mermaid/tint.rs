//! The colours an author gave to boxes, made to suit the page: the hue
//! stays, so that boxes told apart by colour still are, but it is pale on a
//! light page and deep on a dark one.

use crate::theme::Background;

/// Hue, saturation and lightness, each from 0 to 1.
type Hsl = (f32, f32, f32);

/// Below this a colour is a grey.
const GREY: f32 = 0.15;

/// `source` with the fills of its `style` and `classDef` lines softened.
/// A line that sets the colour of its words too is left as it is: its
/// author made them fit. `None` where a fill cannot be read, so its words
/// may not be either.
pub fn softened(source: &str, page: Background) -> Option<String> {
    let lines = source.lines().map(|line| {
        let words = line.trim_start();
        let styles = words.starts_with("style ") || words.starts_with("classDef ");
        match styles && line.contains("fill:") {
            true => soften(line, page),
            false => Some(line.to_string()),
        }
    });
    Some(lines.collect::<Option<Vec<_>>>()?.join("\n"))
}

fn soften(line: &str, page: Background) -> Option<String> {
    // `style Name fill:#f9f, stroke:#333`
    let indent = line.len() - line.trim_start().len();
    let after_word = |from: usize| {
        let word = from + line[from..].find(char::is_whitespace)?;
        Some(word + line[word..].find(|c: char| !c.is_whitespace())?)
    };
    let at = after_word(after_word(indent)?)?;
    let first = &line[..at];
    let list = line[at..].trim_end().trim_end_matches(';');
    let mut parts: Vec<String> = list.split(',').map(|p| p.trim().into()).collect();
    let value = |parts: &[String], name: &str| {
        let found = parts.iter().position(|p| p.starts_with(name))?;
        Some((found, parts[found][name.len()..].trim().to_string()))
    };
    if value(&parts, "color:").is_some() {
        return Some(line.to_string());
    }
    let (at_fill, fill) = value(&parts, "fill:")?;
    if fill == "none" || fill == "transparent" {
        return Some(line.to_string());
    }
    let fill = hsl(&fill)?;
    parts[at_fill] = format!("fill:{}", hex(tint(fill, page)));
    if let Some((at_stroke, stroke)) = value(&parts, "stroke:") {
        if hsl(&stroke).is_some_and(|(_, s, _)| s < GREY) {
            parts[at_stroke] = format!("stroke:{}", hex(edge(fill, page)));
            if let Some((at_width, _)) = value(&parts, "stroke-width:") {
                parts[at_width] = "stroke-width:1px".to_string();
            }
        }
    }
    Some(format!("{first}{}", parts.join(",")))
}

/// The fill of a box. Lighter and darker ones stay a little apart.
fn tint((h, s, l): Hsl, page: Background) -> Hsl {
    match page {
        Background::Light => (h, s.min(0.5), 0.80 + 0.14 * l),
        Background::Dark => (h, s.min(0.25), 0.16 + 0.10 * l),
    }
}

/// The line around it.
fn edge((h, s, _): Hsl, page: Background) -> Hsl {
    match page {
        Background::Light => (h, s.min(0.3), 0.68),
        Background::Dark => (h, s.min(0.25), 0.48),
    }
}

/// Of `#rgb` or `#rrggbb`.
fn hsl(colour: &str) -> Option<Hsl> {
    let digits = colour.strip_prefix('#')?;
    let digit = |i: usize| {
        digits
            .get(i..=i)
            .and_then(|d| u8::from_str_radix(d, 16).ok())
    };
    let part = |i: usize| match digits.len() {
        3 => Some(digit(i)? * 17),
        6 => Some(digit(2 * i)? * 16 + digit(2 * i + 1)?),
        _ => None,
    };
    let [r, g, b] = [part(0)?, part(1)?, part(2)?].map(|c| f32::from(c) / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (l, d) = ((max + min) / 2.0, max - min);
    if d == 0.0 {
        return Some((0.0, 0.0, l));
    }
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    Some((h / 6.0, d / (1.0 - (2.0 * l - 1.0).abs()), l))
}

fn hex((h, s, l): Hsl) -> String {
    let part = |n: f32| {
        let k = (n + h * 12.0) % 12.0;
        let c = l - s * l.min(1.0 - l) * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0);
        (c * 255.0).round() as u8
    };
    format!("#{:02x}{:02x}{:02x}", part(0.0), part(8.0), part(4.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use Background::{Dark, Light};

    #[test]
    fn colours_survive_the_way_there_and_back() {
        for c in ["#ff99ff", "#1d4ed8", "#333333", "#00ff80", "#ffffff"] {
            assert_eq!(hex(hsl(c).unwrap()), c);
        }
        assert_eq!(hsl("#f9f"), hsl("#ff99ff"));
        assert_eq!(hsl("pink"), None);
        assert_eq!(hsl("#é1"), None);
    }

    #[test]
    fn a_loud_box_is_quieter_and_keeps_its_hue() {
        let source = "graph TD\n  A-->B\n  style A fill:#f9f,stroke:#333,stroke-width:2px;";
        let light = softened(source, Light).unwrap();
        assert_eq!(
            light,
            "graph TD\n  A-->B\n  style A fill:#f4ddf4,stroke:#c695c6,stroke-width:1px"
        );
        let dark = softened(source, Dark).unwrap();
        assert!(dark.contains("fill:#4d2e4d"), "{dark}");
        let other_first = softened("style A stroke:#d33,fill:#f9f", Light).unwrap();
        assert_eq!(other_first, "style A stroke:#d33,fill:#f4ddf4");
    }

    #[test]
    fn what_the_author_made_fit_stays() {
        for line in [
            "classDef py fill:#1d4ed8,stroke:#333,color:#fff",
            "style A fill:none,stroke:#333",
            "style A color:#fff, fill:#333",
            "A[fill: the gap] --> B",
        ] {
            assert_eq!(softened(line, Dark).as_deref(), Some(line));
        }
        assert_eq!(softened("style A fill:pink", Dark), None);
    }
}
