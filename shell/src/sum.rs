//! A small calculator.

struct Reader<'a> {
    rest: &'a str,
    /// Sums inside sums, so nobody can exhaust the stack.
    depth: u8,
}

/// The result, if the text is a sum and not just a number or a name.
pub fn solve(text: &str) -> Option<String> {
    let sum = text.trim_start_matches('=').trim();
    let is_one = sum.chars().skip(1).any(|c| "+-*/^%x×÷(".contains(c));
    if !is_one || !sum.starts_with(|c: char| c.is_ascii_digit() || "(-.√".contains(c)) {
        return None;
    }
    let mut reader = Reader { rest: sum, depth: 0 };
    let value = reader.sum()?;
    reader.skip();
    (reader.rest.is_empty() && value.is_finite()).then(|| show(value))
}

fn show(value: f64) -> String {
    // Twelve digits hide that 0.1 + 0.2 is not quite 0.3.
    if value != 0.0 && (value.abs() >= 1e15 || value.abs() < 1e-9) {
        return format!("{value:e}");
    }
    let whole = value.abs().log10().max(0.0) as usize;
    let text = format!("{value:.*}", 12usize.saturating_sub(whole));
    let text =
        if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.') } else { &text };
    if text == "-0" { "0".into() } else { text.into() }
}

impl Reader<'_> {
    fn skip(&mut self) {
        self.rest = self.rest.trim_start();
    }

    fn take(&mut self, signs: &str) -> Option<char> {
        self.skip();
        let sign = self.rest.chars().next().filter(|c| signs.contains(*c))?;
        self.rest = &self.rest[sign.len_utf8()..];
        Some(sign)
    }

    fn sum(&mut self) -> Option<f64> {
        let mut value = self.product()?;
        while let Some(sign) = self.take("+-") {
            let next = self.product()?;
            value = if sign == '+' { value + next } else { value - next };
        }
        Some(value)
    }

    fn product(&mut self) -> Option<f64> {
        let mut value = self.signed()?;
        while let Some(sign) = self.take("*/%x×÷") {
            if sign == '%' && !self.starts_value() {
                value /= 100.0;
                continue;
            }
            let next = self.signed()?;
            value = match sign {
                '/' | '÷' => value / next,
                '%' => value % next,
                _ => value * next,
            };
        }
        Some(value)
    }

    fn starts_value(&mut self) -> bool {
        self.skip();
        self.rest.starts_with(|c: char| c.is_ascii_digit() || "(.".contains(c))
    }

    fn signed(&mut self) -> Option<f64> {
        if self.depth > 60 {
            return None;
        }
        self.depth += 1;
        let value = if self.take("-").is_some() { self.signed().map(|v| -v) } else { self.power() };
        self.depth -= 1;
        value
    }

    fn power(&mut self) -> Option<f64> {
        let base = self.value()?;
        if self.take("^").is_some() { Some(base.powf(self.signed()?)) } else { Some(base) }
    }

    fn value(&mut self) -> Option<f64> {
        if self.take("√").is_some() {
            return self.signed().map(f64::sqrt);
        }
        if self.take("(").is_some() {
            self.depth += 1;
            let value = (self.depth < 60).then(|| self.sum())??;
            self.depth -= 1;
            self.take(")")?;
            return Some(value);
        }
        self.skip();
        let end = self.rest.find(|c: char| !c.is_ascii_digit() && c != '.');
        let (number, rest) = self.rest.split_at(end.unwrap_or(self.rest.len()));
        self.rest = rest;
        number.parse().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::solve;

    #[test]
    fn sums_are_solved() {
        for (sum, result) in [
            ("1+2*3", "7"),
            ("(1 + 2) * 3", "9"),
            ("0.1+0.2", "0.3"),
            ("2^3^2", "512"),
            ("-3^2", "-9"),
            ("10/4", "2.5"),
            ("=7 x 6", "42"),
            ("200*15%", "30"),
            ("17 % 5", "2"),
            ("1/3", "0.333333333333"),
            ("5-5", "0"),
        ] {
            assert_eq!(solve(sum).as_deref(), Some(result), "{sum}");
        }
    }

    #[test]
    fn other_text_is_left_alone() {
        let deep = "(".repeat(100_000) + "1";
        let signs = "-".repeat(100_000) + "1";
        for text in ["", "42", "x-ray", "7-zip", "1/0", "1+", "(1+2", "2 3+1", &deep, &signs] {
            assert_eq!(solve(text), None, "{}", &text[..text.len().min(20)]);
        }
    }
}
