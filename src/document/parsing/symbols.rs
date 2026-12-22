//! Characters of Word's symbol fonts as Unicode.
//!
//! `w:sym` names a font and a character code in it, and text set in the font
//! "Symbol" holds plain letters: "a" there is α. In both, a code may stand in
//! the private-use area: U+F061 for 0x61.

use std::borrow::Cow;

use super::prep::{MARK_CLOSE, MARK_OPEN};

/// "Symbol" from 0x20 to 0x7E.
const SYMBOL_LOW: &str = " !∀#∃%&∋()∗+,−./0123456789:;<=>?\
     ≅ΑΒΧΔΕΦΓΗΙϑΚΛΜΝΟΠΘΡΣΤΥςΩΞΨΖ[∴]⊥_\
     ‾αβχδεφγηιϕκλμνοπθρστυϖωξψζ{|}∼";
/// "Symbol" from 0xA0 to 0xFE.
const SYMBOL_HIGH: &str = "€ϒ′≤⁄∞ƒ♣♦♥♠↔←↑→↓°±″≥×∝∂•÷≠≡≈…⏐⎯↵\
     ℵℑℜ℘⊗⊕∅∩∪⊃⊇⊄⊂⊆∈∉∠∇®©™∏√⋅¬∧∨⇔⇐⇑⇒⇓\
     ◊⟨®©™∑⎛⎜⎝⎡⎢⎣⎧⎨⎩⎪\u{FFFD}⟩∫⌠⎮⌡⎞⎟⎠⎤⎥⎦⎫⎬⎭";

/// What stands for a character with no equal in Unicode, or not known here.
const UNKNOWN: char = '\u{FFFD}';

/// The text of a `w:sym`, whose `code` is hexadecimal.
pub(crate) fn symbol(font: &str, code: &str) -> char {
    let Some(c) = u32::from_str_radix(code, 16).ok().and_then(char::from_u32) else {
        return UNKNOWN;
    };
    match own_code(c) {
        Some(code) => in_font(font, code),
        None if (c as u32) < 0x100 && is_symbol_font(font) => in_font(font, c as u8),
        None => c,
    }
}

/// `text` as it looks in `font`, the markers of the preparation pass left
/// alone.
pub(crate) fn text_in<'a>(font: &str, text: &'a str) -> Cow<'a, str> {
    if !is_symbol_font(font) {
        return Cow::Borrowed(text);
    }
    // Above ASCII, text in "Symbol" is often Unicode already (°, µ).
    let last = if font == "Symbol" { 0x7F } else { 0xFF };
    let mut in_marker = false;
    let shown = text.chars().map(|c| match own_code(c) {
        _ if c == MARK_OPEN || in_marker => {
            in_marker = c != MARK_CLOSE;
            c
        }
        Some(code) => in_font(font, code),
        None if c > ' ' && (c as u32) <= last => in_font(font, c as u8),
        None => c,
    });
    Cow::Owned(shown.collect())
}

fn is_symbol_font(font: &str) -> bool {
    font == "Symbol" || font == "Webdings" || font.starts_with("Wingdings")
}

/// The code in the font of a character in the private-use area.
fn own_code(c: char) -> Option<u8> {
    let code = (c as u32).checked_sub(0xF000)?;
    u8::try_from(code).ok()
}

fn in_font(font: &str, code: u8) -> char {
    let i = usize::from(code);
    match font {
        "Symbol" if code < 0xA0 => SYMBOL_LOW.chars().nth(i.wrapping_sub(0x20)),
        "Symbol" => SYMBOL_HIGH.chars().nth(i - 0xA0),
        "Wingdings" => wingding(code),
        "Wingdings 2" => match code {
            0x4F | 0x53 | 0x54 => Some('☒'),
            0x50 => Some('✓'),
            0x52 => Some('☑'),
            0xA3 => Some('☐'),
            _ => None,
        },
        _ if is_symbol_font(font) => None,
        _ => Some(char::from(code)).filter(|c| !c.is_control()),
    }
    .unwrap_or(UNKNOWN)
}

/// The characters of "Wingdings" that documents use: bullets, boxes, ticks
/// and arrows.
fn wingding(code: u8) -> Option<char> {
    Some(match code {
        0x20 => ' ',
        0x4A => '☺',
        0x4C => '☹',
        0x6C => '●',
        0x6E => '■',
        0x6F | 0x70 | 0x71 | 0x72 | 0xA8 => '☐',
        0x75 => '◆',
        0x76 => '❖',
        0x77 => '◆',
        0x9F => '•',
        0xA1 => '○',
        0xA7 => '▪',
        0xD8 => '➢',
        0xDF | 0xE7 => '←',
        0xE0 | 0xE8 => '→',
        0xE1 | 0xE9 => '↑',
        0xE2 | 0xEA => '↓',
        0xF0 => '⇨',
        0xFB => '✗',
        0xFC => '✓',
        0xFD => '☒',
        0xFE => '☑',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_become_unicode() {
        let shown: String = [
            ("Symbol", "F0B0"),
            ("Symbol", "F0B1"),
            ("Symbol", "F02D"),
            ("Symbol", "F061"),
            ("Symbol", "44"),
            ("Symbol", "F0FE"),
            ("Symbol", "F07E"),
            ("Wingdings", "F0A8"),
            ("Wingdings", "F0FE"),
            ("Wingdings", "F0E0"),
            ("Arial", "00B5"),
            ("Arial", "F041"),
            ("Webdings", "F041"),
            ("Symbol", "F07F"),
            ("Symbol", "FFFFFFFF"),
        ]
        .map(|(font, code)| symbol(font, code))
        .into_iter()
        .collect();
        assert_eq!(shown, "°±−αΔ⎭∼☐☑→µA\u{FFFD}\u{FFFD}\u{FFFD}");
    }

    #[test]
    fn letters_in_the_symbol_font_are_greek() {
        assert_eq!(text_in("Symbol", "a = 5°, \u{F06D}m"), "α = 5°, μμ");
        assert_eq!(text_in("Wingdings", "¨ o"), "☐ ☐");
        assert_eq!(text_in("Arial", "a"), "a");
        let marked = "\u{E000}F1\u{E001}";
        assert_eq!(
            text_in("Symbol", &format!("b{marked}b")),
            format!("β{marked}β")
        );
    }
}
