// SPDX-License-Identifier: GPL-3.0-or-later
//! Exact, bounded scientific quantities. Never evaluate a Typst or math
//! expression, expand powers of ten or convert a measurement to floating point.
#[path = "paper_boundary.rs"]
mod boundary;
use std::ops::Range;
const LIMIT: usize = 1024;

#[derive(Debug, PartialEq, Eq)]
struct Decimal {
    negative: bool,
    significant: String,
    power: i32,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Quantity {
    amount: Decimal,
    uncertainty: Option<Decimal>,
    percent: bool,
}

fn space(s: &str) -> &str {
    s.trim_start_matches([' ', '\t', '\u{a0}', '\u{202f}', '\u{2009}'])
}

fn digits(s: &str) -> (&str, &str) {
    s.split_at(
        s.bytes()
            .take(LIMIT + 1)
            .take_while(u8::is_ascii_digit)
            .count(),
    )
}

fn exponent(s: &str) -> Option<(i32, &str)> {
    let enclosed = s.starts_with('(');
    let s = s.strip_prefix('(').unwrap_or(s);
    let negative = s.starts_with(['-', '−']);
    let (n, tail) = digits(s.strip_prefix(['-', '+', '−']).unwrap_or(s));
    if n.is_empty() || n.len() > 6 {
        return None;
    }
    let power = n.parse::<i32>().ok()?;
    let tail = if enclosed {
        tail.strip_prefix(')')?
    } else {
        tail
    };
    Some((if negative { -power } else { power }, tail))
}

fn decimal(s: &str) -> Option<(Decimal, &str)> {
    let sign = s.starts_with(['-', '−']);
    let (whole, mut rest) = digits(s.strip_prefix(['-', '+', '−']).unwrap_or(s));
    let mut fractional = "";
    if let Some(next) = rest.strip_prefix('.')
        && next.as_bytes().first().is_some_and(u8::is_ascii_digit)
    {
        (fractional, rest) = digits(next);
    }
    if whole.is_empty() || whole.len() + fractional.len() > LIMIT {
        return None;
    }
    let mut power = 0;
    if let Some(next) = rest.strip_prefix(['e', 'E'])
        && (next.starts_with(['+', '-', '−'])
            || next.as_bytes().first().is_some_and(u8::is_ascii_digit))
    {
        (power, rest) = exponent(next)?;
    } else if let Some(next) = space(rest)
        .strip_prefix(['×', 'x', '*'])
        .or_else(|| space(rest).strip_prefix("times"))
        && let Some(scale) = space(next).strip_prefix("10")
        && let Some(e) = space(scale).strip_prefix('^')
    {
        (power, rest) = exponent(space(e))?;
    }
    let mut significant = format!("{whole}{fractional}");
    let trimmed = significant.trim_matches('0');
    if trimmed.is_empty() {
        significant.clear();
        power = 0;
    } else {
        power += (significant.len() - significant.trim_end_matches('0').len()) as i32
            - fractional.len() as i32;
        significant = trimmed.to_owned();
    }
    Some((
        Decimal {
            negative: sign && !significant.is_empty(),
            significant,
            power,
        },
        rest,
    ))
}

fn parse(s: &str) -> Option<(Quantity, usize)> {
    let (amount, mut tail) = decimal(s)?;
    let mut uncertainty = None;
    if let Some(next) = space(tail)
        .strip_prefix('±')
        .or_else(|| space(tail).strip_prefix("+-"))
    {
        let (error, end) = decimal(space(next))?;
        if error.negative {
            return None;
        }
        tail = end;
        uncertainty = Some(error);
    }
    let percent = if let Some(end) = space(tail).strip_prefix(['%', '％']) {
        tail = end;
        true
    } else {
        false
    };
    let consumed = s.len() - tail.len();
    (consumed <= LIMIT).then_some((
        Quantity {
            amount,
            uncertainty,
            percent,
        },
        consumed,
    ))
}

pub(super) fn quantity(s: &str) -> Option<Quantity> {
    if s.len() > LIMIT {
        return None;
    }
    parse(s).filter(|(_, n)| *n == s.len()).map(|(v, _)| v)
}

// Check both ends against the manuscript, not just the author's excerpt.
// A match inside 31.3, -1.3, 1.3e-2 or the uncertainty is never a claim.
pub(super) fn complete(text: &str, span: &Range<usize>) -> bool {
    let Some(before) = text.get(..span.start) else {
        return false;
    };
    let Some(after) = text.get(span.end..) else {
        return false;
    };
    let Some(key) = text.get(span.clone()) else {
        return false;
    };
    boundary::whole(before, key, after)
        && parse(&text[span.start..]).is_some_and(|(_, n)| span.start + n == span.end)
}

fn tokens(s: &str) -> impl Iterator<Item = (Quantity, Range<usize>)> + '_ {
    let mut offset = 0;
    std::iter::from_fn(move || {
        while offset < s.len() {
            let pos = offset;
            let ch = s[pos..].chars().next()?;
            offset += ch.len_utf8();
            if !(ch.is_ascii_digit() || "+-−".contains(ch)) {
                continue;
            }
            if let Some((value, size)) = parse(&s[pos..]) {
                offset = pos + size;
                let span = pos..offset;
                if complete(s, &span) {
                    return Some((value, span));
                }
            } else if ch.is_ascii_digit() {
                offset += s[offset..].bytes().take_while(u8::is_ascii_digit).count();
            }
        }
        None
    })
}

pub(super) fn only_number(claim: &str) -> Option<Range<usize>> {
    let mut values = tokens(claim);
    let (_, span) = values.next()?;
    values.next().is_none().then_some(span)
}

pub(super) fn select_number(claim: &str, observed: Option<&str>) -> Option<Range<usize>> {
    let Some(value) = observed else {
        return only_number(claim);
    };
    let mut candidates = tokens(claim)
        .map(|(_, range)| range)
        .filter(|span| &claim[span.clone()] == value);
    let first = candidates.next()?;
    candidates.next().is_none().then_some(first)
}

pub(super) fn includes(quote: &str, expected: &str) -> bool {
    quantity(expected).is_some_and(|value| tokens(quote).any(|(v, _)| v == value))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_without_rounding_or_unit_loss() {
        for (a, b) in [
            ("0.00130", "1.3e-3"),
            ("−1.30 × 10^(-3)", "-13E-4"),
            ("00130.0", "1.3 × 10^2"),
            ("+1.3 ± 0.2 %", "13e-1 ± 2e-1％"),
            ("-0.0", "0e+999999"),
        ] {
            assert!(quantity(a).is_some(), "{a}");
            assert_eq!(quantity(a), quantity(b), "{a}");
        }
        for (a, b) in [
            ("9007199254740993", "9007199254740992"),
            ("1.3 ± 0.2", "1.3 ± 0.3"),
            ("1%", "0.01"),
            ("1.30", "1.3%"),
            ("1.3", "1.3 ± 0.2"),
        ] {
            assert_ne!(quantity(a), quantity(b));
        }
        for invalid in [
            "1E+",
            "1.3 ± -1",
            "1.3.2",
            "NaN",
            ".",
            "1e9999999",
            "100-400",
            "1,000",
            "1/2",
        ] {
            assert!(quantity(invalid).is_none(), "{invalid}");
        }
    }

    #[test]
    fn never_match_part_of_a_quantity() {
        for wrong in [
            "1.3e2",
            "1.3 × 10^-1",
            "1.3 ± 2",
            "1.3 %",
            "1.30%",
            "-1.3",
            "− 1.3",
            "1.3⁻³",
            "31.3",
            "1,001.3",
            "1.3,000",
            "4 ± 1.3",
        ] {
            assert!(!includes(wrong, "1.3"), "{wrong}");
        }
        assert!(includes("value: 1.3 × 10^-3 (x).", "0.00130"));
        assert!(includes("割合は1.30 ± 0.20%です。", "1.3±0.2%"));
        assert_eq!(only_number("1.2 and 1.4"), None);
        assert_eq!(only_number("rate 1.2 times"), Some(5..8));
        assert!(!complete("31.3", &(1..4)));
    }
}
