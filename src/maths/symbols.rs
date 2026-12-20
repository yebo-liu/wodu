//! The symbols of LaTeX.

/// What a symbol is to its neighbours: it decides the space between them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// A letter or a number.
    Ord,
    /// ∑ or ∫.
    Op,
    /// sin.
    Func,
    Bin,
    Rel,
    Open,
    Close,
    Punct,
    /// A fraction.
    Inner,
}

use Class::*;

/// Commands that are one symbol. The first of a symbol is the one to write
/// it with.
#[rustfmt::skip]
const SYMBOLS: &[(&str, &str, Class)] = &[
    ("alpha", "α", Ord), ("beta", "β", Ord), ("gamma", "γ", Ord), ("delta", "δ", Ord),
    ("varepsilon", "ε", Ord), ("epsilon", "ϵ", Ord), ("zeta", "ζ", Ord), ("eta", "η", Ord),
    ("theta", "θ", Ord), ("vartheta", "ϑ", Ord), ("iota", "ι", Ord), ("kappa", "κ", Ord),
    ("lambda", "λ", Ord), ("mu", "μ", Ord), ("nu", "ν", Ord), ("xi", "ξ", Ord),
    ("pi", "π", Ord), ("varpi", "ϖ", Ord), ("rho", "ρ", Ord), ("varrho", "ϱ", Ord),
    ("sigma", "σ", Ord), ("varsigma", "ς", Ord), ("tau", "τ", Ord), ("upsilon", "υ", Ord),
    ("phi", "φ", Ord), ("varphi", "φ", Ord), ("chi", "χ", Ord), ("psi", "ψ", Ord),
    ("omega", "ω", Ord),
    ("Gamma", "Γ", Ord), ("Delta", "Δ", Ord), ("Theta", "Θ", Ord), ("Lambda", "Λ", Ord),
    ("Xi", "Ξ", Ord), ("Pi", "Π", Ord), ("Sigma", "Σ", Ord), ("Upsilon", "Υ", Ord),
    ("Phi", "Φ", Ord), ("Psi", "Ψ", Ord), ("Omega", "Ω", Ord),
    ("infty", "∞", Ord), ("partial", "∂", Ord), ("nabla", "∇", Ord), ("hbar", "ℏ", Ord),
    ("ell", "ℓ", Ord), ("Re", "ℜ", Ord), ("Im", "ℑ", Ord), ("aleph", "ℵ", Ord),
    ("emptyset", "∅", Ord), ("varnothing", "∅", Ord), ("forall", "∀", Ord), ("exists", "∃", Ord),
    ("nexists", "∄", Ord), ("neg", "¬", Ord), ("lnot", "¬", Ord), ("top", "⊤", Ord),
    ("bot", "⊥", Ord), ("angle", "∠", Ord), ("triangle", "△", Ord), ("square", "□", Ord),
    ("degree", "°", Ord), ("prime", "′", Ord), ("dots", "…", Ord), ("ldots", "…", Ord),
    ("cdots", "⋯", Ord), ("vdots", "⋮", Ord), ("ddots", "⋱", Ord), ("surd", "√", Ord),
    ("dagger", "†", Ord), ("imath", "ı", Ord), ("jmath", "ȷ", Ord), ("wp", "℘", Ord),
    ("star", "⋆", Bin), ("ast", "∗", Bin), ("circ", "∘", Bin), ("bullet", "∙", Bin),
    ("pm", "±", Bin), ("mp", "∓", Bin), ("times", "×", Bin), ("div", "÷", Bin),
    ("cdot", "·", Bin), ("cup", "∪", Bin), ("cap", "∩", Bin), ("setminus", "∖", Bin),
    ("wedge", "∧", Bin), ("land", "∧", Bin), ("vee", "∨", Bin), ("lor", "∨", Bin),
    ("oplus", "⊕", Bin), ("ominus", "⊖", Bin), ("otimes", "⊗", Bin), ("odot", "⊙", Bin),
    ("leq", "≤", Rel), ("le", "≤", Rel), ("geq", "≥", Rel), ("ge", "≥", Rel),
    ("leqslant", "⩽", Rel), ("geqslant", "⩾", Rel), ("neq", "≠", Rel), ("ne", "≠", Rel),
    ("approx", "≈", Rel), ("equiv", "≡", Rel), ("sim", "∼", Rel), ("simeq", "≃", Rel),
    ("cong", "≅", Rel), ("propto", "∝", Rel), ("ll", "≪", Rel), ("gg", "≫", Rel),
    ("lesssim", "≲", Rel), ("gtrsim", "≳", Rel), ("asymp", "≍", Rel), ("doteq", "≐", Rel),
    ("triangleq", "≜", Rel), ("prec", "≺", Rel), ("succ", "≻", Rel),
    ("in", "∈", Rel), ("notin", "∉", Rel), ("ni", "∋", Rel), ("subset", "⊂", Rel),
    ("supset", "⊃", Rel), ("subseteq", "⊆", Rel), ("supseteq", "⊇", Rel),
    ("mid", "∣", Rel), ("parallel", "∥", Rel), ("perp", "⟂", Rel), ("vdash", "⊢", Rel),
    ("models", "⊨", Rel), ("therefore", "∴", Rel), ("because", "∵", Rel),
    ("to", "→", Rel), ("rightarrow", "→", Rel), ("leftarrow", "←", Rel), ("gets", "←", Rel),
    ("leftrightarrow", "↔", Rel), ("uparrow", "↑", Rel), ("downarrow", "↓", Rel),
    ("longrightarrow", "⟶", Rel), ("longleftarrow", "⟵", Rel), ("mapsto", "↦", Rel),
    ("Rightarrow", "⇒", Rel), ("Leftarrow", "⇐", Rel), ("Leftrightarrow", "⇔", Rel),
    ("implies", "⟹", Rel), ("Longrightarrow", "⟹", Rel), ("impliedby", "⟸", Rel),
    ("iff", "⟺", Rel), ("hookrightarrow", "↪", Rel), ("rightleftharpoons", "⇌", Rel),
    ("colon", ":", Punct),
    ("sum", "∑", Op), ("prod", "∏", Op), ("coprod", "∐", Op), ("int", "∫", Op),
    ("iint", "∬", Op), ("iiint", "∭", Op), ("oint", "∮", Op), ("bigcup", "⋃", Op),
    ("bigcap", "⋂", Op), ("bigoplus", "⨁", Op), ("bigotimes", "⨂", Op),
    ("bigvee", "⋁", Op), ("bigwedge", "⋀", Op),
    ("langle", "⟨", Open), ("rangle", "⟩", Close), ("lfloor", "⌊", Open),
    ("rfloor", "⌋", Close), ("lceil", "⌈", Open), ("rceil", "⌉", Close),
    ("lvert", "|", Open), ("rvert", "|", Close), ("lVert", "‖", Open), ("rVert", "‖", Close),
    ("lbrace", "{", Open), ("rbrace", "}", Close), ("lbrack", "[", Open), ("rbrack", "]", Close),
    ("vert", "|", Ord), ("Vert", "‖", Ord), ("backslash", "\\", Ord),
];

/// Functions, which are named upright.
pub const FUNCTIONS: &[&str] = &[
    "arccos", "arcsin", "arctan", "arg", "cos", "cosh", "cot", "coth", "csc", "deg", "det", "dim",
    "exp", "gcd", "hom", "inf", "ker", "lg", "lim", "liminf", "limsup", "ln", "log", "max", "min",
    "Pr", "sec", "sin", "sinh", "sup", "tan", "tanh",
];

/// Functions with what they range over below them.
pub const RANGING: &[&str] = &[
    "det", "gcd", "inf", "lim", "liminf", "limsup", "max", "min", "Pr", "sup",
];

/// The symbol that command `name` is.
pub fn symbol(name: &str) -> Option<(&'static str, Class)> {
    let found = SYMBOLS.iter().find(|s| s.0 == name)?;
    Some((found.1, found.2))
}

/// The command that writes `c`.
pub fn command(c: char) -> Option<&'static str> {
    let is = |s: &str| s.chars().eq([c]);
    if c.is_ascii() || c == '·' || c == '…' {
        return None;
    }
    SYMBOLS.iter().find(|s| is(s.1)).map(|s| s.0)
}

const RAISED: (&str, &str) = (
    "0123456789+−-=()abcdefghijklmnoprstuvwxyzABDEGHIJKLMNOPRTUVWαβγδεθιφχ′°∗*⊤",
    "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁻⁼⁽⁾ᵃᵇᶜᵈᵉᶠᵍʰⁱʲᵏˡᵐⁿᵒᵖʳˢᵗᵘᵛʷˣʸᶻᴬᴮᴰᴱᴳᴴᴵᴶᴷᴸᴹᴺᴼᴾᴿᵀᵁⱽᵂᵅᵝᵞᵟᵋᶿᶥᵠᵡ′°**ᵀ",
);
const LOWERED: (&str, &str) = (
    "0123456789+−-=()aehijklmnoprstuvxβγρφχ",
    "₀₁₂₃₄₅₆₇₈₉₊₋₋₌₍₎ₐₑₕᵢⱼₖₗₘₙₒₚᵣₛₜᵤᵥₓᵦᵧᵨᵩᵪ",
);

fn each(text: &str, (from, to): (&str, &str)) -> Option<String> {
    let one = |c| {
        let at = from.chars().position(|f| f == c)?;
        to.chars().nth(at)
    };
    text.chars().map(one).collect()
}

/// Small letters are hard to read in a longer word.
fn long(text: &str) -> bool {
    text.chars().count() > 3 && text.chars().all(char::is_alphabetic)
}

/// `text` as a superscript, where there are such letters.
pub fn raised(text: &str) -> Option<String> {
    match text {
        _ if long(text) => None,
        "∘" => Some("°".into()),
        _ => each(text, RAISED),
    }
}

/// `text` as a subscript, where there are such letters.
pub fn lowered(text: &str) -> Option<String> {
    match long(text) {
        true => None,
        false => each(text, LOWERED),
    }
}

/// Letters in the style of `\mathbb`, `\mathcal` or `\mathfrak`.
pub fn lettered(style: &str, c: char) -> Option<char> {
    // Some were there before the others, at places of their own.
    let early = match style {
        "mathbb" => "CℂHℍNℕPℙQℚRℝZℤ",
        "mathfrak" => "CℭHℌIℑRℜZℨ",
        _ => "BℬEℰFℱHℋIℐLℒMℳRℛeℯgℊoℴ",
    };
    let early: Vec<char> = early.chars().collect();
    if let Some(pair) = early.chunks(2).find(|pair| pair[0] == c) {
        return Some(pair[1]);
    }
    let (upper, lower) = match style {
        "mathbb" => (0x1D538, 0x1D552),
        "mathfrak" => (0x1D504, 0x1D51E),
        _ => (0x1D49C, 0x1D4B6),
    };
    match c {
        'A'..='Z' => char::from_u32(upper + (c as u32 - 'A' as u32)),
        'a'..='z' => char::from_u32(lower + (c as u32 - 'a' as u32)),
        '0'..='9' if style == "mathbb" => char::from_u32(0x1D7D8 + (c as u32 - '0' as u32)),
        _ => None,
    }
}
