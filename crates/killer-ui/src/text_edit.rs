//! What every text field shares beyond typing: the words a double click selects.

use std::cell::Cell;

thread_local! {
    static DOUBLE_CLICK: Cell<bool> = const { Cell::new(false) };
}

/// The host marks the press it is about to dispatch as the second of a double click.
pub fn set_double_click(double: bool) {
    DOUBLE_CLICK.with(|flag| flag.set(double));
}

pub fn double_click() -> bool {
    DOUBLE_CLICK.with(Cell::get)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Space,
    Word,
    Other,
}

fn class(c: char) -> Class {
    if c.is_whitespace() {
        Class::Space
    } else if c.is_alphanumeric() || c == '_' {
        Class::Word
    } else {
        Class::Other
    }
}

/// The run a double click at caret position `at` selects: the one after the caret, else the one before it.
pub fn word_at(chars: &[char], at: usize) -> (usize, usize) {
    let at = at.min(chars.len());
    let pick = |index: usize| class(chars[index]) != Class::Space;
    let anchor = if at < chars.len() && pick(at) {
        at
    } else if at > 0 && pick(at - 1) {
        at - 1
    } else if at < chars.len() {
        at
    } else if at > 0 {
        at - 1
    } else {
        return (0, 0);
    };
    let kind = class(chars[anchor]);
    let mut start = anchor;
    while start > 0 && class(chars[start - 1]) == kind {
        start -= 1;
    }
    let mut end = anchor + 1;
    while end < chars.len() && class(chars[end]) == kind {
        end += 1;
    }
    (start, end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(text: &str) -> Vec<char> {
        text.chars().collect()
    }

    #[test]
    fn a_double_click_selects_the_word_around_the_caret() {
        let text = chars("buy Adena, now");
        assert_eq!(word_at(&text, 6), (4, 9));
        assert_eq!(word_at(&text, 4), (4, 9));
        assert_eq!(word_at(&text, 9), (9, 10));
        assert_eq!(word_at(&text, 3), (0, 3));
        assert_eq!(word_at(&text, 14), (11, 14));
        assert_eq!(word_at(&chars("Привет мир"), 2), (0, 6));
        assert_eq!(word_at(&[], 0), (0, 0));
    }
}
