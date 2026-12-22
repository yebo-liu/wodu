//! Folds over heading sections: which sections hold a screen line or an
//! element, and the fold commands as changes to the set of closed headings
//! (element indices, as in [`LayoutOptions::folds`]).
//!
//! [`LayoutOptions::folds`]: crate::layout::LayoutOptions

use std::collections::BTreeSet;

use crate::layout::{DocLayout, Pos};
use crate::vim::Fold;

const NO_FOLD: &str = "E490: No fold found";

/// Index into `l.sections` of the innermost section whose heading line or
/// body holds screen line `line`. A line without text belongs to the block
/// above it (as in [`DocLayout::text_pos`]). None before the first heading.
pub fn section_at(l: &DocLayout, line: usize) -> Option<usize> {
    if l.is_empty() {
        return None;
    }
    let t = l.text_pos(Pos { line, col: 0 });
    let element = l.blocks.get(t.block)?.element;
    // Sections are nested and in document order: the innermost one holding
    // `element` is the last one that does.
    l.sections
        .iter()
        .rposition(|s| s.element <= element && element < s.end)
}

/// Sections that hide `element` when closed: those it lies strictly inside
/// (after the heading, before the end), outermost first.
pub fn containing(l: &DocLayout, element: usize) -> Vec<usize> {
    (0..l.sections.len())
        .filter(|&i| {
            let s = &l.sections[i];
            s.element < element && element < s.end
        })
        .collect()
}

/// Sections holding screen line `line`, innermost first.
fn enclosing(l: &DocLayout, line: usize) -> Vec<usize> {
    let Some(inner) = section_at(l, line) else {
        return Vec::new();
    };
    let element = l.sections[inner].element;
    (0..=inner)
        .rev()
        .filter(|&i| {
            let s = &l.sections[i];
            s.element <= element && element < s.end
        })
        .collect()
}

/// Section `i` and every section nested inside it.
fn with_nested(l: &DocLayout, i: usize) -> impl Iterator<Item = usize> + '_ {
    let outer = l.sections[i];
    (i..l.sections.len()).take_while(move |&j| l.sections[j].element < outer.end)
}

/// Apply a fold command with the cursor on screen line `cursor_line`.
/// `Err` carries the message to show (vim's E490) and leaves `folds` as is.
pub fn apply(
    l: &DocLayout,
    folds: &mut BTreeSet<usize>,
    cursor_line: usize,
    f: Fold,
) -> Result<(), String> {
    let here = enclosing(l, cursor_line);
    let closed = |i: usize| folds.contains(&l.sections[i].element);
    // The cursor sits on a closed fold: its heading line or the blank below.
    let on_closed = here.first().is_some_and(|&i| closed(i));
    // A section with nothing after its heading has nothing to fold.
    let close_target = here
        .iter()
        .copied()
        .find(|&i| !closed(i) && l.sections[i].end > l.sections[i].element + 1);
    let open_target = here.iter().copied().find(|&i| closed(i));
    let no_fold = || NO_FOLD.to_string();
    let element = |i: usize| l.sections[i].element;

    match f {
        Fold::Toggle if on_closed => return apply(l, folds, cursor_line, Fold::Open),
        Fold::Toggle => return apply(l, folds, cursor_line, Fold::Close),
        Fold::ToggleRecursive if on_closed => {
            return apply(l, folds, cursor_line, Fold::OpenRecursive)
        }
        Fold::ToggleRecursive => return apply(l, folds, cursor_line, Fold::CloseRecursive),
        Fold::Close => {
            let i = close_target.ok_or_else(no_fold)?;
            folds.insert(element(i));
        }
        Fold::Open => {
            let i = open_target.ok_or_else(no_fold)?;
            folds.remove(&element(i));
        }
        Fold::CloseRecursive => {
            let i = close_target.ok_or_else(no_fold)?;
            folds.extend(with_nested(l, i).map(element));
        }
        Fold::OpenRecursive => {
            let i = open_target.ok_or_else(no_fold)?;
            for j in with_nested(l, i) {
                folds.remove(&element(j));
            }
        }
        Fold::CloseAll => *folds = l.sections.iter().map(|s| s.element).collect(),
        Fold::OpenAll => folds.clear(),
        Fold::More | Fold::Less => {
            let level = fold_level(l, folds);
            let level = if f == Fold::More {
                level.saturating_sub(1)
            } else {
                level.saturating_add(1)
            };
            *folds = l
                .sections
                .iter()
                .filter(|s| s.level > level)
                .map(|s| s.element)
                .collect();
        }
    }
    Ok(())
}

/// Vim's `foldlevel` for the current folds: headings deeper than it are
/// closed. One less than the shallowest closed heading, or the deepest
/// heading level when nothing is closed.
fn fold_level(l: &DocLayout, folds: &BTreeSet<usize>) -> u8 {
    let closed = l.sections.iter().filter(|s| folds.contains(&s.element));
    match closed.map(|s| s.level).min() {
        Some(min) => min.saturating_sub(1),
        None => l.sections.iter().map(|s| s.level).max().unwrap_or(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::test_util::*;

    /// 0 "front", 3 "A", 6 "intro", 9 "A.1", 11 "body", 14 "B".
    fn layout() -> DocLayout {
        let d = doc(vec![
            para("front"),
            heading(1, "A", None),
            para("intro"),
            heading(2, "A.1", None),
            para("body"),
            heading(1, "B", None),
        ]);
        DocLayout::build(&d, 40, &opts())
    }

    #[test]
    fn section_at_finds_the_innermost_section() {
        let l = layout();
        // Air above a heading belongs to what comes before it.
        for line in 0..=14 {
            let section = match line {
                0..3 => None,
                3..9 => Some(0),
                9..14 => Some(1),
                _ => Some(2),
            };
            assert_eq!(section_at(&l, line), section, "line {line}");
        }
        assert_eq!(section_at(&DocLayout::default(), 0), None);
    }

    #[test]
    fn containing_lists_sections_that_hide_an_element() {
        let l = layout();
        assert_eq!(containing(&l, 0), Vec::<usize>::new());
        assert_eq!(containing(&l, 1), Vec::<usize>::new());
        assert_eq!(containing(&l, 2), vec![0]);
        assert_eq!(containing(&l, 3), vec![0]);
        assert_eq!(containing(&l, 4), vec![0, 1]);
        assert_eq!(containing(&l, 5), Vec::<usize>::new());
    }

    #[test]
    fn errors_leave_the_folds_alone() {
        let l = layout();
        let mut folds = BTreeSet::from([99]);
        assert_eq!(
            apply(&l, &mut folds, 0, Fold::Close),
            Err("E490: No fold found".into())
        );
        assert_eq!(folds, BTreeSet::from([99]));
    }
}
