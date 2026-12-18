//! A small hand-written calculator for the launcher.
//!
//! Grammar (lowest to highest precedence):
//!
//! ```text
//! expr    := term (('+' | '-') term)*
//! term    := unary (('*' | '/' | '%') unary)*
//! unary   := ('-' | '+') unary | power
//! power   := primary (('^' | '**') unary)?        right associative
//! primary := number | hex | constant | function unary | '(' expr ')'
//! ```
//!
//! Numbers are decimals (`1`, `2.5`, `.5`), hex integers (`0xff`); constants are `pi` and `e`;
//! functions are `sqrt sin cos tan log ln abs round` (radians, `log` is base 10). `%` is modulo.
//! `×`, `÷` and `−` are accepted as operators. A trailing `=` is ignored.

/// A successful evaluation.
#[derive(Clone, Debug, PartialEq)]
pub struct Calculation {
    pub value: f64,
    /// The value formatted for display and copying.
    pub text: String,
}

/// Evaluate `input` when it is an arithmetic expression worth showing a result for.
///
/// Plain numbers and lone constants (`42`, `pi`, `-3`) are not "worth showing": typing them is
/// far more often the start of an app name than a calculation. Hex literals are, since the
/// decimal value is new information.
pub fn evaluate(input: &str) -> Option<Calculation> {
    let input = input.trim();
    let input = input.strip_suffix('=').unwrap_or(input).trim_end();
    if input.is_empty() {
        return None;
    }
    let tokens = tokenize(input)?;
    let mut p = Parser {
        tokens,
        pos: 0,
        interesting: false,
    };
    let value = p.expr()?;
    if p.pos != p.tokens.len() || !p.interesting || !value.is_finite() {
        return None;
    }
    Some(Calculation {
        value,
        text: format_number(value),
    })
}

/// Evaluate any expression, including plain numbers (used with the explicit `=` prefix).
pub fn evaluate_any(input: &str) -> Option<Calculation> {
    let input = input.trim();
    let input = input.strip_suffix('=').unwrap_or(input).trim_end();
    let tokens = tokenize(input)?;
    let mut p = Parser {
        tokens,
        pos: 0,
        interesting: false,
    };
    let value = p.expr()?;
    if p.pos != p.tokens.len() || !value.is_finite() {
        return None;
    }
    Some(Calculation {
        value,
        text: format_number(value),
    })
}

/// Format a result: integers without a fraction, otherwise up to 12 significant digits with
/// trailing zeros trimmed; very large or tiny magnitudes in scientific notation.
pub fn format_number(v: f64) -> String {
    if v == 0.0 {
        return "0".into();
    }
    let a = v.abs();
    if !(1e-9..1e15).contains(&a) {
        let s = format!("{v:.11e}");
        // Trim the mantissa's trailing zeros: 1.50000000000e20 -> 1.5e20.
        if let Some((m, e)) = s.split_once('e') {
            let m = if m.contains('.') {
                m.trim_end_matches('0').trim_end_matches('.')
            } else {
                m
            };
            return format!("{m}e{e}");
        }
        return s;
    }
    let int_digits = a.log10().floor() as i32 + 1;
    let decimals = (12 - int_digits).clamp(0, 12) as usize;
    let s = format!("{v:.decimals$}");
    let s = if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    };
    if s == "-0" {
        "0".into()
    } else {
        s
    }
}

/// Hex form of an integral result (`0xFF`), for the subtitle.
pub fn hex_of(v: f64) -> Option<String> {
    if v.fract() != 0.0 || v.abs() >= 2f64.powi(53) {
        return None;
    }
    let i = v as i64;
    Some(if i < 0 {
        format!("-0x{:X}", -i)
    } else {
        format!("0x{i:X}")
    })
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Hex(f64),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Caret,
    LParen,
    RParen,
}

fn tokenize(s: &str) -> Option<Vec<Tok>> {
    let chars: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            ' ' | '\t' => i += 1,
            '+' => {
                out.push(Tok::Plus);
                i += 1
            }
            '-' | '−' => {
                out.push(Tok::Minus);
                i += 1
            }
            '*' | '×' => {
                if c == '*' && chars.get(i + 1) == Some(&'*') {
                    out.push(Tok::Caret);
                    i += 2;
                } else {
                    out.push(Tok::Star);
                    i += 1;
                }
            }
            '/' | '÷' => {
                out.push(Tok::Slash);
                i += 1
            }
            '%' => {
                out.push(Tok::Percent);
                i += 1
            }
            '^' => {
                out.push(Tok::Caret);
                i += 1
            }
            '(' => {
                out.push(Tok::LParen);
                i += 1
            }
            ')' => {
                out.push(Tok::RParen);
                i += 1
            }
            '0' if matches!(chars.get(i + 1), Some('x') | Some('X')) => {
                let start = i + 2;
                let mut j = start;
                while j < chars.len() && chars[j].is_ascii_hexdigit() {
                    j += 1;
                }
                if j == start || j - start > 13 {
                    return None;
                }
                let digits: String = chars[start..j].iter().collect();
                out.push(Tok::Hex(i64::from_str_radix(&digits, 16).ok()? as f64));
                i = j;
            }
            c if c.is_ascii_digit() || c == '.' => {
                let start = i;
                let mut dots = 0;
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                    if chars[i] == '.' {
                        dots += 1;
                    }
                    i += 1;
                }
                if dots > 1 {
                    return None;
                }
                let text: String = chars[start..i].iter().collect();
                if text == "." {
                    return None;
                }
                out.push(Tok::Num(text.parse().ok()?));
            }
            c if c.is_ascii_alphabetic() => {
                let start = i;
                while i < chars.len() && chars[i].is_ascii_alphanumeric() {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                out.push(Tok::Ident(word.to_ascii_lowercase()));
            }
            'π' => {
                out.push(Tok::Ident("pi".into()));
                i += 1
            }
            _ => return None,
        }
    }
    Some(out)
}

struct Parser {
    tokens: Vec<Tok>,
    pos: usize,
    /// Something beyond a plain literal happened (operator, function, hex literal).
    interesting: bool,
}

/// Nesting limit so a pathological input cannot overflow the stack.
const MAX_DEPTH: usize = 64;

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.tokens.get(self.pos).cloned();
        self.pos += 1;
        t
    }

    fn expr(&mut self) -> Option<f64> {
        self.expr_depth(0)
    }

    fn expr_depth(&mut self, depth: usize) -> Option<f64> {
        if depth > MAX_DEPTH {
            return None;
        }
        let mut v = self.term(depth)?;
        loop {
            match self.peek() {
                Some(Tok::Plus) => {
                    self.pos += 1;
                    self.interesting = true;
                    v += self.term(depth)?;
                }
                Some(Tok::Minus) => {
                    self.pos += 1;
                    self.interesting = true;
                    v -= self.term(depth)?;
                }
                _ => return Some(v),
            }
        }
    }

    fn term(&mut self, depth: usize) -> Option<f64> {
        let mut v = self.unary(depth)?;
        loop {
            match self.peek() {
                Some(Tok::Star) => {
                    self.pos += 1;
                    self.interesting = true;
                    v *= self.unary(depth)?;
                }
                Some(Tok::Slash) => {
                    self.pos += 1;
                    self.interesting = true;
                    v /= self.unary(depth)?;
                }
                Some(Tok::Percent) => {
                    self.pos += 1;
                    self.interesting = true;
                    v %= self.unary(depth)?;
                }
                _ => return Some(v),
            }
        }
    }

    fn unary(&mut self, depth: usize) -> Option<f64> {
        if depth > MAX_DEPTH {
            return None;
        }
        match self.peek() {
            Some(Tok::Minus) => {
                self.pos += 1;
                Some(-self.unary(depth + 1)?)
            }
            Some(Tok::Plus) => {
                self.pos += 1;
                self.unary(depth + 1)
            }
            _ => self.power(depth),
        }
    }

    fn power(&mut self, depth: usize) -> Option<f64> {
        let base = self.primary(depth)?;
        if self.peek() == Some(&Tok::Caret) {
            self.pos += 1;
            self.interesting = true;
            let exp = self.unary(depth + 1)?;
            return Some(base.powf(exp));
        }
        Some(base)
    }

    fn primary(&mut self, depth: usize) -> Option<f64> {
        match self.next()? {
            Tok::Num(n) => Some(n),
            Tok::Hex(n) => {
                self.interesting = true;
                Some(n)
            }
            Tok::LParen => {
                let v = self.expr_depth(depth + 1)?;
                match self.next()? {
                    Tok::RParen => Some(v),
                    _ => None,
                }
            }
            Tok::Ident(name) => match name.as_str() {
                "pi" => Some(std::f64::consts::PI),
                "e" => Some(std::f64::consts::E),
                "tau" => Some(std::f64::consts::TAU),
                f => {
                    let func: fn(f64) -> f64 = match f {
                        "sqrt" => f64::sqrt,
                        "sin" => f64::sin,
                        "cos" => f64::cos,
                        "tan" => f64::tan,
                        "log" => f64::log10,
                        "ln" => f64::ln,
                        "abs" => f64::abs,
                        "round" => f64::round,
                        "floor" => f64::floor,
                        "ceil" => f64::ceil,
                        "exp" => f64::exp,
                        _ => return None,
                    };
                    self.interesting = true;
                    let arg = self.unary(depth + 1)?;
                    Some(func(arg))
                }
            },
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn val(s: &str) -> f64 {
        evaluate(s)
            .unwrap_or_else(|| panic!("{s:?} did not evaluate"))
            .value
    }

    fn text(s: &str) -> String {
        evaluate(s)
            .unwrap_or_else(|| panic!("{s:?} did not evaluate"))
            .text
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn basic_arithmetic() {
        assert_eq!(val("1+2"), 3.0);
        assert_eq!(val("7 - 10"), -3.0);
        assert_eq!(val("6*7"), 42.0);
        assert_eq!(val("1/4"), 0.25);
        assert_eq!(val("10 % 3"), 1.0);
        assert_eq!(val("2^10"), 1024.0);
        assert_eq!(val("2**3"), 8.0);
        assert_eq!(val("3 × 4 ÷ 2 − 1"), 5.0);
    }

    #[test]
    fn precedence_and_associativity() {
        assert_eq!(val("2+3*4"), 14.0);
        assert_eq!(val("(2+3)*4"), 20.0);
        assert_eq!(val("10-4-3"), 3.0);
        assert_eq!(val("64/4/2"), 8.0);
        assert_eq!(val("2^3^2"), 512.0); // right associative
        assert_eq!(val("-2^2"), -4.0);
        assert_eq!(val("(-2)^2"), 4.0);
        assert_eq!(val("2^-1"), 0.5);
        assert_eq!(val("2*-3"), -6.0);
        assert_eq!(val("--3+0"), 3.0);
        assert_eq!(val("+4*1"), 4.0);
        assert_eq!(val("((((1+1))))*2"), 4.0);
    }

    #[test]
    fn decimals() {
        assert_eq!(val("1.5*2"), 3.0);
        assert_eq!(val(".5+.25"), 0.75);
        assert_eq!(text("0.1+0.2"), "0.3");
        assert_eq!(text("1/3"), "0.333333333333");
        assert_eq!(text("2/3"), "0.666666666667");
        assert_eq!(text("100/7"), "14.2857142857");
    }

    #[test]
    fn functions_and_constants() {
        assert_eq!(val("sqrt(16)"), 4.0);
        assert_eq!(val("sqrt 16 + 1"), 5.0);
        assert!(close(val("sin(pi/2)"), 1.0));
        assert!(close(val("cos(0)"), 1.0));
        assert!(close(val("tan(pi/4)"), 1.0));
        assert_eq!(val("log(1000)"), 3.0);
        assert!(close(val("ln(e)"), 1.0));
        assert_eq!(val("abs(-5)"), 5.0);
        assert_eq!(val("round(2.5)"), 3.0);
        assert_eq!(val("round(-2.4)"), -2.0);
        assert!(close(val("2*pi"), std::f64::consts::TAU));
        assert!(close(val("e^2"), std::f64::consts::E.powi(2)));
        assert_eq!(val("SQRT(9)"), 3.0);
        assert!(close(val("π*1"), std::f64::consts::PI));
    }

    #[test]
    fn hex_literals() {
        assert_eq!(val("0xff"), 255.0);
        assert_eq!(val("0x10 + 1"), 17.0);
        assert_eq!(val("0XA*2"), 20.0);
        assert!(evaluate("0x").is_none());
        assert!(evaluate("0xg").is_none());
        assert_eq!(hex_of(255.0).as_deref(), Some("0xFF"));
        assert_eq!(hex_of(-16.0).as_deref(), Some("-0x10"));
        assert_eq!(hex_of(1.5), None);
    }

    #[test]
    fn plain_values_are_not_calculations() {
        for s in ["42", "3.14", "pi", "e", "-5", "(7)", ""] {
            assert!(evaluate(s).is_none(), "{s:?} should not show a result");
        }
        assert_eq!(evaluate_any("42").unwrap().value, 42.0);
        assert_eq!(evaluate_any("-5").unwrap().value, -5.0);
    }

    #[test]
    fn rejects_non_math_and_errors() {
        for s in [
            "firefox", "sin", "1+", "(1+2", "1+2)", "2..3", "1 2", "foo(2)", "e3", "1/0",
            "sqrt(-1)", "ln(0)", "2^99999", "$5+1", ".", "1 + * 2",
        ] {
            assert!(evaluate(s).is_none(), "{s:?} should not evaluate");
        }
    }

    #[test]
    fn trailing_equals_and_whitespace() {
        assert_eq!(val("  2 + 2 = "), 4.0);
        assert_eq!(val("2+2="), 4.0);
    }

    #[test]
    fn deep_nesting_is_bounded() {
        let deep = format!("{}1{}", "(".repeat(500), ")".repeat(500));
        assert!(evaluate(&deep).is_none());
        let minus = format!("{}1+1", "-".repeat(500));
        assert!(evaluate(&minus).is_none());
    }

    #[test]
    fn formatting() {
        assert_eq!(format_number(0.0), "0");
        assert_eq!(format_number(-0.0), "0");
        assert_eq!(format_number(5.0), "5");
        assert_eq!(format_number(-12.5), "-12.5");
        assert_eq!(format_number(123456789012.0), "123456789012");
        assert_eq!(format_number(1e20), "1e20");
        assert_eq!(format_number(1.5e20), "1.5e20");
        assert_eq!(format_number(2.5e-12), "2.5e-12");
        assert_eq!(text("2^64"), "1.84467440737e19");
        assert_eq!(text("0.000001*1"), "0.000001");
    }
}
