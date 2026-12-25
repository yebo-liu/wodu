//! The look of the page. One accent, from the terminal's own palette, for
//! headings and links; the rest of the hierarchy is weight, space and shades
//! between the terminal's text and its background. Fills must suit that
//! background, or dark text lands on a dark fill.

use std::cell::Cell;
use std::sync::OnceLock;
use std::time::Duration;

use ratatui::style::{Color, Modifier, Style};

type Rgb = (u8, u8, u8);

/// The terminal's own text and background colours and which kind of
/// background that is, when it said so and shows 24-bit colour.
static PAPER: OnceLock<(Background, Rgb, Rgb)> = OnceLock::new();

thread_local! {
    /// What the interface is drawn on (see [`set_current`]).
    static CURRENT: Cell<Background> = const { Cell::new(Background::Dark) };
}

/// The background that [`accent`], [`muted`] and [`faint`] suit from now on.
pub fn set_current(background: Background) {
    CURRENT.set(background);
}

/// [`Background::accent`] for the interface around the text.
pub fn accent() -> Style {
    Style::default().fg(CURRENT.get().accent())
}

/// [`Background::muted`] for the interface around the text.
pub fn muted() -> Style {
    Style::default().fg(CURRENT.get().muted())
}

/// [`Background::faint`] for the interface around the text.
pub fn faint() -> Style {
    Style::default().fg(CURRENT.get().faint())
}

/// The title of a sidebar, readable also when its border is faint.
pub fn title(focused: bool) -> Style {
    let style = if focused { accent() } else { muted() };
    style.add_modifier(Modifier::BOLD)
}

/// `part` of the way from `from` to `to`.
fn mix(from: Rgb, to: Rgb, part: f32) -> Color {
    let at = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * part).round() as u8;
    Color::Rgb(at(from.0, to.0), at(from.1, to.1), at(from.2, to.2))
}

/// The terminal's background, as vim's `background` option names it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Background {
    #[default]
    Dark,
    Light,
}

impl Background {
    /// `dark` or `light`; anything else is None.
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "dark" => Some(Background::Dark),
            "light" => Some(Background::Light),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Background::Dark => "dark",
            Background::Light => "light",
        }
    }

    /// `part` of the way from the terminal's background to its text colour,
    /// or `dark` or `light` where those are not known.
    fn shade(self, part: f32, dark: Color, light: Color) -> Color {
        match PAPER.get() {
            Some((background, text, paper)) if *background == self => mix(*paper, *text, part),
            _ if self == Background::Dark => dark,
            _ => light,
        }
    }

    /// Headings, links, citations and what is chosen. Plain blue is hard to read on
    /// black in many terminals.
    pub fn accent(self) -> Color {
        match self {
            Background::Dark => Color::LightBlue,
            Background::Light => Color::Blue,
        }
    }

    /// Text that stands back: captions, bullets, labels.
    pub fn muted(self) -> Color {
        self.shade(0.62, Color::DarkGray, Color::DarkGray)
    }

    /// Rules, borders and the lines of tables.
    pub fn faint(self) -> Color {
        self.shade(0.25, Color::Indexed(240), Color::Indexed(249))
    }

    /// Behind code, and the bars above and below the text.
    pub fn fill(self) -> Color {
        self.shade(0.07, Color::Indexed(236), Color::Indexed(254))
    }

    /// The status bar and the tab in front.
    pub fn status(self) -> Style {
        Style::default().bg(self.fill())
    }

    /// The selected entry of a list or the sidebar; `focused` when the list
    /// has the keys. The text keeps the terminal's own colour, so only a
    /// fill that suits the background is set.
    pub fn selection(self, focused: bool) -> Style {
        let bg = match focused {
            true => self.shade(0.16, Color::Rgb(40, 50, 70), Color::Rgb(196, 214, 238)),
            false => self.shade(0.08, Color::Rgb(35, 35, 35), Color::Rgb(222, 222, 222)),
        };
        Style::default().bg(bg)
    }

    /// The selected entry of a picker list.
    pub fn picker_selection(self) -> Style {
        self.selection(true).add_modifier(Modifier::BOLD)
    }

    /// Search matches other than the current one.
    pub fn search_match(self) -> Style {
        match self {
            Background::Dark => Style::default().bg(Color::Indexed(240)),
            Background::Light => Style::default().bg(Color::Indexed(251)),
        }
    }

    /// Behind text a comment is attached to (with colour on).
    pub fn comment(self) -> Color {
        match self {
            Background::Dark => Color::Rgb(72, 62, 18),
            Background::Light => Color::Rgb(248, 225, 140),
        }
    }

    /// Behind text the reader highlighted. When it is `selected`, the colour
    /// itself, with near-black on it (the terminal's own black may be light).
    pub fn highlight(self, ink: crate::highlights::Ink, selected: bool) -> Style {
        let (r, g, b) = ink.rgb();
        if selected {
            return Style::default()
                .bg(Color::Rgb(r, g, b))
                .fg(Color::Rgb(20, 20, 20));
        }
        let paper = match (PAPER.get(), self) {
            (Some((background, _, paper)), _) if *background == self => *paper,
            (_, Background::Dark) => (30, 30, 30),
            (_, Background::Light) => (255, 255, 255),
        };
        Style::default().bg(mix(paper, (r, g, b), 0.45))
    }

    /// Equations in their own colour (with colour on): bright on dark,
    /// the terminal's text colour on light.
    pub fn equation(self) -> Color {
        match self {
            Background::Dark => Color::White,
            Background::Light => Color::Reset,
        }
    }
}

/// The background to use: `choice` (`dark`, `light`, or `auto`/None to
/// ask). Asking queries the terminal's background colour (OSC 11), then
/// reads `COLORFGBG`, and falls back to dark.
pub fn background(choice: Option<&str>) -> Background {
    if let Some(b) = choice.and_then(Background::parse) {
        return b;
    }
    let mut options = terminal_colorsaurus::QueryOptions::default();
    options.timeout = Duration::from_secs(1);
    let Ok(palette) = terminal_colorsaurus::color_palette(options) else {
        return from_colorfgbg(std::env::var("COLORFGBG").ok().as_deref());
    };
    let background = match palette.theme_mode() {
        terminal_colorsaurus::ThemeMode::Light => Background::Light,
        terminal_colorsaurus::ThemeMode::Dark => Background::Dark,
    };
    let depth = std::env::var("COLORTERM").unwrap_or_default();
    if matches!(depth.as_str(), "truecolor" | "24bit") {
        let text = palette.foreground.scale_to_8bit();
        let paper = palette.background.scale_to_8bit();
        // Asked once: what was there first is as good.
        let _ = PAPER.set((background, text, paper));
    }
    background
}

/// `COLORFGBG="15;0"`: the last field is the background's ANSI index;
/// 7 and 9-15 are light.
fn from_colorfgbg(value: Option<&str>) -> Background {
    let bg = value
        .and_then(|v| v.rsplit(';').next())
        .and_then(|n| n.trim().parse::<u8>().ok());
    match bg {
        Some(7 | 9..=15) => Background::Light,
        _ => Background::Dark,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_parse_both_ways() {
        for b in [Background::Dark, Background::Light] {
            assert_eq!(Background::parse(b.name()), Some(b));
        }
        assert_eq!(Background::parse(" Light "), Some(Background::Light));
        assert_eq!(Background::parse("auto"), None);
    }

    #[test]
    fn a_choice_wins_without_asking() {
        assert_eq!(background(Some("light")), Background::Light);
        assert_eq!(background(Some("dark")), Background::Dark);
    }

    #[test]
    fn colorfgbg_names_the_background() {
        assert_eq!(from_colorfgbg(Some("0;15")), Background::Light);
        assert_eq!(from_colorfgbg(Some("0;default;15")), Background::Light);
        assert_eq!(from_colorfgbg(Some("15;0")), Background::Dark);
        assert_eq!(from_colorfgbg(Some("nonsense")), Background::Dark);
        assert_eq!(from_colorfgbg(None), Background::Dark);
    }

    #[test]
    fn light_fills_are_light() {
        let light = |c: Color| match c {
            Color::Rgb(r, g, b) => (r as u16 + g as u16 + b as u16) / 3 > 160,
            Color::Indexed(i) => i >= 248,
            _ => false,
        };
        let l = Background::Light;
        assert!(light(l.status().bg.unwrap()));
        assert!(light(l.selection(true).bg.unwrap()));
        assert!(light(l.selection(false).bg.unwrap()));
        assert!(light(l.search_match().bg.unwrap()));
        assert!(light(l.comment()));
    }
}
