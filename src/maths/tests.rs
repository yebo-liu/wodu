use super::*;

fn drawn(latex: &str) -> Vec<String> {
    drawn_in(latex, 80)
}

fn drawn_in(latex: &str, width: usize) -> Vec<String> {
    let drawing = draw(latex, width).unwrap_or_else(|| panic!("{latex}: not drawn"));
    let text = |row: &Vec<Piece>| row.iter().map(|p| p.0.as_str()).collect();
    drawing.rows.iter().map(text).collect()
}

#[test]
fn running_text_has_symbols() {
    for (latex, shown) in [
        (r"\alpha^2+\beta^2", "α² + β²"),
        ("E=mc^{2}", "E = mc²"),
        (
            r"\omega_{AB} = -1.5\,^{\circ}/\mathrm{Myr}",
            "ω_AB = −1.5°/Myr",
        ),
        (r"x_i^2 - (-1)", "xᵢ² − (−1)"),
        (r"\hat{\omega} \times \mathbf{r}", "ω\u{302} × r"),
        (r"\frac{a+b}{2}", "(a + b)/2"),
        (r"\frac{\partial u}{\partial x}", "∂u/(∂x)"),
        (r"\frac{1}{2a}", "1/(2a)"),
        (r"\frac{x_1}{x_2}", "x₁/x₂"),
        (r"\sqrt{2}+\sqrt{ab}+\sqrt[3]{x}", "√2 + √(ab) + ∛x"),
        (r"\sum_{k=0}^{n} a_k", "∑ₖ₌₀ⁿ aₖ"),
        (r"\lim_{x\to 0} \sin x", "lim_(x→0) sin x"),
        (r"f(x, y) = 1,000", "f(x, y) = 1,000"),
        (r"\{x \in \mathbb{R} \mid x > 0\}", "{x ∈ ℝ ∣ x > 0}"),
        (r"\left|\frac{a}{b}\right| \leq 5\%", "|a/b| ≤ 5%"),
        (r"90^\circ\text{ to the west}", "90° to the west"),
        (r"e^{-t/\tau}", "e^(−t/τ)"),
        (r"x'' \not= y", "x′′ ≠ y"),
        (r"\binom{n}{k}", "(n choose k)"),
        ("x_{AB}^2 + T_{liquid} + a_{max}", "x²_AB + T_liquid + aₘₐₓ"),
        (r"\frac{k}{|k|}", "k/|k|"),
        (r"\frac{1}{2}(\bar{x}-y)", "1/2 (x\u{304} − y)"),
        (r"SO(3)^C/SO(3)", "SO(3)^C/SO(3)"),
        (
            r"\arctan\left(\tfrac{1}{2} \tan I\right) f",
            "arctan(1/2 tan I)f",
        ),
        (r"\frac{\mathrm{SSE}(\hat A)}{\sigma^2}", "SSE(A\u{302})/σ²"),
        (r"\boldsymbol{\Omega}\cdot\vec v", "Ω · v\u{20D7}"),
    ] {
        assert_eq!(plain(latex).as_deref(), Some(shown), "{latex}");
    }
}

#[test]
fn names_of_a_program_are_not_maths() {
    for latex in ["HOME/bin:", "S/notes.txt", "x\"; y=", "gmt_user"] {
        assert!(!likely(latex), "{latex}");
    }
    for latex in ["x", "ab = c", "T_{max}", r"\sin x + \text{more}", "E=mc^2"] {
        assert!(likely(latex), "{latex}");
    }
}

#[test]
fn letters_lean_and_vectors_are_bold() {
    let look = |bold, italic| Look { bold, italic };
    assert_eq!(
        line(r"\mathbf{v} = 2x").unwrap(),
        [
            ("v".to_string(), look(true, false)),
            (" = 2".to_string(), look(false, false)),
            ("x".to_string(), look(false, true)),
        ]
    );
}

#[test]
fn what_is_not_known_is_left() {
    for latex in [
        r"\unheard{x}",
        r"\frac{a}",
        "{x",
        "x}",
        r"\left( x",
        r"\begin{tikzcd} a \end{tikzcd}",
        "",
        " ",
        "5 and $",
        "a # b",
        r"\",
        "x^",
        r"\widehat{AB}",
    ] {
        assert_eq!(plain(latex), None, "{latex}");
    }
    let deep = "{".repeat(100_000);
    assert_eq!(plain(&deep), None);
    assert_eq!(plain(&r"\hat".repeat(100_000)), None);
    assert_eq!(plain(&r"\sqrt[".repeat(10_000)), None);
}

#[test]
fn fractions_stand_on_three_lines() {
    assert_eq!(
        drawn(r"x = \frac{-b \pm \sqrt{b^2-4ac}}{2a}"),
        [
            "     −b ± √(b² − 4ac)",
            "x = ──────────────────",
            "            2a",
        ]
    );
    let base = draw(r"x = \frac{1}{2}", 80).unwrap().base;
    assert_eq!(base, 1);
}

#[test]
fn limits_stand_above_and_below() {
    assert_eq!(
        drawn(r"(x+a)^n = \sum_{k=0}^{n} \binom{n}{k} x^k a^{n-k}"),
        [
            "            n  ⎛n⎞",
            "(x + a)ⁿ =  ∑  ⎜ ⎟xᵏaⁿ⁻ᵏ",
            "           k=0 ⎝k⎠",
        ]
    );
    assert_eq!(drawn(r"\int_0^1 f(x)\,dx"), ["∫₀¹ f(x) dx"]);
}

#[test]
fn scripts_without_small_letters_stand_higher_or_lower() {
    assert_eq!(drawn("M_{AB}x"), ["M  x", " AB"]);
    assert_eq!(drawn(r"e^{-t/\tau}x"), [" −t/τ", "e    x"]);
    assert_eq!(
        drawn(r"\left(\frac{a}{b}\right)^2_{AB}"),
        ["⎛ a ⎞²", "⎜───⎟", "⎝ b ⎠AB"]
    );
}

#[test]
fn tall_roots_matrices_and_cases() {
    assert_eq!(
        drawn(r"\sqrt{\frac{a}{b}}"),
        [" ┌────", " │  a", " │ ───", "√│  b"]
    );
    assert_eq!(
        drawn(
            r"R = \begin{pmatrix} \cos\theta & -\sin\theta \\ \sin\theta & \cos\theta \end{pmatrix}"
        ),
        ["R = ⎛cos θ  −sin θ⎞", "    ⎝sin θ  cos θ ⎠"]
    );
    assert_eq!(
        drawn(r"f = \begin{cases} 1 & x > 0 \\ 0 & \text{otherwise} \end{cases}"),
        ["f = ⎰ 1  x > 0", "    ⎱ 0  otherwise"]
    );
    assert_eq!(
        drawn(r"\begin{aligned} a &= b + c \\ d + e &= f \end{aligned}"),
        ["    a = b + c", "d + e = f"]
    );
    assert_eq!(
        drawn(r"\boxed{x=1}"),
        ["┌───────┐", "│ x = 1 │", "└───────┘"]
    );
    assert_eq!(
        drawn(r"\underbrace{a+b}_{\text{sum}}"),
        ["a + b", "╰─┬─╯", " sum"]
    );
}

#[test]
fn a_long_equation_goes_on_at_a_sign() {
    assert_eq!(
        drawn_in("aaaa + bbbb = cccc + dddd", 12),
        ["aaaa + bbbb", "  = cccc", "  + dddd"]
    );
    assert_eq!(draw("aaaaaaaaaaaaaaaa", 12), None);
}
