// SPDX-License-Identifier: GPL-3.0-or-later
//! Numeric edges shared by the manuscript scanner and PDF excerpt verifier.
//! A literal substring search is useful for finding candidates, but a partial
//! number must never be accepted as a verified quantity.
pub(super) fn whole(before: &str, key: &str, after: &str) -> bool {
    if key.starts_with(char::is_numeric) || key.starts_with(['+', '-', '−']) {
        let mut left = before.chars().rev();
        if left.next().is_some_and(|c| {
            c.is_ascii_alphanumeric()
                || c.is_numeric()
                || (".,".contains(c) && left.next().is_some_and(char::is_numeric))
        }) || before
            .trim_end()
            .ends_with(['+', '-', '−', '±', '×', '^', '⁻', '⁺'])
        {
            return false;
        }
    }
    if key.ends_with(char::is_numeric) || key.ends_with(')') && key.contains('^') {
        let mut right = after.chars();
        let rest = after.trim_start();
        if right.next().is_some_and(|c| {
            c.is_numeric() || (".,".contains(c) && right.next().is_some_and(char::is_numeric))
        }) || rest.starts_with(['±', '%', '％', '×', '^', '⁺', '⁻'])
            || rest.starts_with("+-")
            || rest
                .strip_prefix(['e', 'E'])
                .is_some_and(|e| e.starts_with(char::is_numeric) || e.starts_with(['+', '-', '−']))
            || rest
                .strip_prefix(['x', '*'])
                .or_else(|| rest.strip_prefix("times"))
                .is_some_and(|tail| tail.trim_start().starts_with("10"))
        {
            return false;
        }
    }
    true
}
#[cfg(test)]
mod tests {
    use super::whole;
    #[test]
    fn reject_a_truncated_quantity() {
        for (left, right) in [
            ("- ", ""),
            (" − ", ""),
            ("", " %"),
            ("1,00", ""),
            (" ± ", ""),
            ("", " ± 2"),
            ("", " × 10⁻³"),
            ("", "e-3"),
            ("", "⁻³"),
            ("", " times 10^4"),
            ("", "4"),
            ("", ",000"),
            ("", ".2"),
            ("", " x10⁴"),
        ] {
            assert!(!whole(left, "1.3", right), "{left}1.3{right}");
        }
        assert!(whole("値は", "1.3", "です。"));
        assert!(whole("Rate: ", "1.3", " times."));
        assert!(whole("Rate: ", "-1.3", " m/s."));
    }
}
