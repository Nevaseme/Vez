// SPDX-License-Identifier: GPL-3.0-or-later
//! Convert one selected LaTeX formula. Unsupported input yields no partial edit.
use anyhow::{Context as _, Result, bail, ensure};
use std::{iter::Peekable, str::Chars};

struct Formula<'a>(Peekable<Chars<'a>>);

fn symbol(name: &str) -> Result<&str> {
    Ok(match name {
        "infty" => "infinity",
        "pm" => "plus.minus",
        "cdot" => "dot.op",
        "le" => "lt.eq",
        "ge" => "gt.eq",
        "leq" => "lt.eq",
        "geq" => "gt.eq",
        "neq" => "eq.not",
        "to" => "arrow.r",
        "rightarrow" => "arrow.r",
        "leftarrow" => "arrow.l",
        "partial" => "diff",
        "int" => "integral",
        "prod" => "product",
        "dots" => "dots.h",
        "ldots" => "dots.h",
        "left" => "",
        "right" => "",
        "ne" => "eq.not",
        "Delta" | "Gamma" | "Lambda" | "Omega" | "Phi" | "Pi" | "Psi" | "Sigma" | "Theta"
        | "Xi" | "alpha" | "approx" | "beta" | "chi" | "cos" | "delta" | "det" | "epsilon"
        | "eta" | "exp" | "gamma" | "in" | "iota" | "kappa" | "lambda" | "lim" | "ln" | "log"
        | "max" | "min" | "mu" | "nabla" | "nu" | "omega" | "phi" | "pi" | "psi" | "rho"
        | "sigma" | "sin" | "sum" | "tan" | "tau" | "theta" | "times" | "upsilon" | "xi"
        | "zeta" => name,
        _ => bail!("Unsupported LaTeX command: \\{name}"),
    })
}

impl Formula<'_> {
    fn argument(&mut self, depth: usize) -> Result<String> {
        while self.0.next_if(|ch| ch.is_whitespace()).is_some() {}
        ensure!(
            self.0.next() == Some('{'),
            "Use braces around formula arguments."
        );
        let text = self.parse(depth + 1)?;
        ensure!(!text.is_empty(), "Missing formula argument.");
        Ok(text)
    }

    fn parse(&mut self, depth: usize) -> Result<String> {
        ensure!(depth < 48, "Formula is too deeply nested.");
        let mut out = String::new();
        while let Some(ch) = self.0.next() {
            match ch {
                '}' => {
                    ensure!(depth > 0, "Extra closing brace.");
                    return Ok(out.trim().to_owned());
                }
                '{' => {
                    out.push('(');
                    out.push_str(&self.parse(depth + 1)?);
                    out.push(')');
                }
                '\\' => {
                    if self.0.next_if(|c| ",;:! ".contains(*c)).is_some() {
                        out.push(' ');
                        continue;
                    }
                    let mut name = String::new();
                    while let Some(c) = self.0.next_if(char::is_ascii_alphabetic) {
                        name.push(c);
                    }
                    let value = match name.as_str() {
                        "frac" | "tfrac" | "dfrac" => {
                            format!("frac({}, {})", self.argument(depth)?, self.argument(depth)?)
                        }
                        "sqrt" | "hat" | "bar" | "vec" | "dot" | "ddot" | "tilde" => {
                            format!("{name}({})", self.argument(depth)?)
                        }
                        _ => symbol(&name)?.to_owned(),
                    };
                    if value.is_empty() {
                        continue;
                    }
                    if out.ends_with(char::is_alphanumeric) {
                        out.push(' ');
                    }
                    out.push_str(&value);
                    if self.0.peek().is_some_and(|c| c.is_alphanumeric()) {
                        out.push(' ');
                    }
                }
                '#' | '@' | '$' | '"' | '%' => bail!("Unsupported formula syntax."),
                _ => {
                    if ch.is_alphabetic() && out.ends_with(char::is_alphabetic) {
                        out.push(' ');
                    }
                    out.push(ch);
                }
            }
        }
        ensure!(depth == 0, "Missing closing brace.");
        Ok(out.trim().to_owned())
    }
}

/// Count unescaped delimiters directly on the buffer, without copying it.
pub fn inside_math(before: impl Iterator<Item = char>) -> bool {
    let mut math = false;
    let mut slash = false;
    for ch in before {
        if ch == '$' && !slash {
            math = !math;
        }
        slash = ch == '\\' && !slash;
    }
    math
}

pub fn convert(raw: &str, mut inline: bool) -> Result<String> {
    let mut src = raw.trim();
    let mut block = false;
    for (start, end) in [("$$", "$$"), ("$", "$"), ("\\[", "\\]"), ("\\(", "\\)")] {
        if let Some(body) = src.strip_prefix(start) {
            src = body
                .strip_suffix(end)
                .context("Incomplete formula delimiters.")?;
            inline = false;
            block = matches!(start, "$$" | "\\[");
            break;
        }
    }
    ensure!(
        !src.is_empty() && src.chars().take(16_001).count() <= 16_000,
        "Select one short LaTeX formula."
    );
    let result = Formula(src.chars().peekable()).parse(0)?;
    ensure!(!result.is_empty(), "Empty formula.");
    let replacement = if inline {
        result
    } else if block {
        format!("$ {result} $")
    } else {
        format!("${result}$")
    };
    // A whole-line selection often includes the end of the paragraph.
    // Keep the whitespace around the converted formula and preserve undo.
    let left = &raw[..raw.len() - raw.trim_start().len()];
    let right = &raw[raw.trim_end().len()..];
    Ok(format!("{left}{replacement}{right}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_preserves_display_and_inline_math() -> Result<()> {
        assert_eq!(convert(r"\frac{a}{\sqrt{b}}", true)?, "frac(a, sqrt(b))");
        assert_eq!(
            convert(r"\[2\alpha+\frac{\pi}{xy}\]", true)?,
            "$ 2 alpha+frac(pi, x y) $"
        );
        assert_eq!(
            convert(r"$\hat{v}\to\infty$", true)?,
            "$hat(v)arrow.r infinity$"
        );
        assert_eq!(convert(r"$$x_{i}$$", false)?, "$ x_(i) $");
        assert_eq!(convert(r"\sqrt{a}", false)?, "$sqrt(a)$");
        assert_eq!(convert("  \\frac{a}{b}\n", false)?, "  $frac(a, b)$\n");
        assert!(inside_math(r"日本語 \$ $x ".chars()));
        assert!(!inside_math(r"$x$ \$".chars()));
        Ok(())
    }
    #[test]
    fn invalid_input_returns_no_partial_edit() {
        for src in [
            r"\usepackage{x}",
            r"\frac{a}",
            "a}",
            "{",
            "$b",
            r"\sqrt{}",
            r"##",
            "$",
            r"\left",
        ] {
            assert!(convert(src, false).is_err(), "{src}");
        }
        assert!(convert(&"{".repeat(200), false).is_err());
        assert!(convert(&"x".repeat(16001), false).is_err());
    }
}
