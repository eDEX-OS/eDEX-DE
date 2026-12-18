//! A small Markdown subset for chat messages, laid out into lines ahead of drawing so the
//! measured height and the drawn text always agree.
//!
//! Blocks: `#` headings, `-`/`*`/`+` bullets, `1.` numbered items (hanging indent), `>` quotes
//! and fenced code. Inline: `**bold**`, `__bold__`, `*italic*`, `_italic_`, `` `code` `` and
//! `[text](url)` links. Anything else is shown as typed.

use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Normal,
    Bold,
    Italic,
    Code,
    Link,
    Quote,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// Indent in columns.
    pub indent: usize,
    pub runs: Vec<(String, Style)>,
}

impl Line {
    pub fn text(&self) -> String {
        self.runs.iter().map(|(t, _)| t.as_str()).collect()
    }
}

/// Lay `text` out into lines of at most `cols` columns.
pub fn layout(text: &str, cols: usize) -> Vec<Line> {
    let cols = cols.max(8);
    let mut out = Vec::new();
    let mut in_code = false;
    for raw in text.lines() {
        let trimmed = raw.trim_start();
        if trimmed.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            wrap(&[(raw.to_string(), Style::Code)], 2, 2, cols, &mut out);
            continue;
        }
        if trimmed.is_empty() {
            out.push(Line {
                indent: 0,
                runs: Vec::new(),
            });
            continue;
        }
        let lead = raw.len() - trimmed.len();
        let nest = (lead / 2).min(4) * 2;
        if let Some(h) = heading(trimmed) {
            let runs = inline(h)
                .into_iter()
                .map(|(t, s)| (t, if s == Style::Normal { Style::Bold } else { s }))
                .collect::<Vec<_>>();
            wrap(&runs, 0, 0, cols, &mut out);
        } else if let Some(rest) = bullet(trimmed) {
            let mut runs = vec![("• ".to_string(), Style::Normal)];
            runs.extend(inline(rest));
            wrap(&runs, nest, nest + 2, cols, &mut out);
        } else if let Some((num, rest)) = numbered(trimmed) {
            let marker = format!("{num}. ");
            let hang = nest + marker.width();
            let mut runs = vec![(marker, Style::Normal)];
            runs.extend(inline(rest));
            wrap(&runs, nest, hang, cols, &mut out);
        } else if let Some(rest) = trimmed.strip_prefix('>') {
            let mut runs = vec![("│ ".to_string(), Style::Quote)];
            runs.extend(
                inline(rest.trim_start())
                    .into_iter()
                    .map(|(t, s)| (t, if s == Style::Normal { Style::Quote } else { s })),
            );
            wrap(&runs, 0, 2, cols, &mut out);
        } else {
            wrap(&inline(trimmed), nest, nest, cols, &mut out);
        }
    }
    while out.last().is_some_and(|l| l.runs.is_empty()) {
        out.pop();
    }
    if out.is_empty() {
        out.push(Line {
            indent: 0,
            runs: Vec::new(),
        });
    }
    out
}

fn heading(s: &str) -> Option<&str> {
    let hashes = s.chars().take_while(|c| *c == '#').count();
    (1..=6)
        .contains(&hashes)
        .then(|| s[hashes..].strip_prefix(' '))
        .flatten()
}

fn bullet(s: &str) -> Option<&str> {
    ["- ", "* ", "+ ", "• "]
        .iter()
        .find_map(|p| s.strip_prefix(p))
}

fn numbered(s: &str) -> Option<(&str, &str)> {
    let digits = s.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 || digits > 3 {
        return None;
    }
    let rest = &s[digits..];
    let rest = rest
        .strip_prefix(". ")
        .or_else(|| rest.strip_prefix(") "))?;
    Some((&s[..digits], rest))
}

/// Inline markup into styled runs.
pub fn inline(s: &str) -> Vec<(String, Style)> {
    let chars: Vec<char> = s.chars().collect();
    let mut runs: Vec<(String, Style)> = Vec::new();
    let mut buf = String::new();
    let flush = |buf: &mut String, runs: &mut Vec<(String, Style)>| {
        if !buf.is_empty() {
            runs.push((std::mem::take(buf), Style::Normal));
        }
    };
    let find = |from: usize, pat: &[char]| -> Option<usize> {
        (from..chars.len().saturating_sub(pat.len() - 1)).find(|&j| chars[j..j + pat.len()] == *pat)
    };
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let prev_ok = i == 0 || !chars[i - 1].is_alphanumeric();
        // `code`
        if c == '`' {
            if let Some(end) = find(i + 1, &['`']) {
                flush(&mut buf, &mut runs);
                runs.push((chars[i + 1..end].iter().collect(), Style::Code));
                i = end + 1;
                continue;
            }
        }
        // **bold** / __bold__
        if (c == '*' || c == '_') && chars.get(i + 1) == Some(&c) && (c == '*' || prev_ok) {
            if let Some(end) = find(i + 2, &[c, c]) {
                if end > i + 2 {
                    flush(&mut buf, &mut runs);
                    for (t, s) in inline(&chars[i + 2..end].iter().collect::<String>()) {
                        runs.push((t, if s == Style::Normal { Style::Bold } else { s }));
                    }
                    i = end + 2;
                    continue;
                }
            }
        }
        // *italic* / _italic_ (not "a * b", not snake_case)
        if (c == '*' || c == '_')
            && prev_ok
            && chars
                .get(i + 1)
                .is_some_and(|n| !n.is_whitespace() && *n != c)
        {
            if let Some(end) = find(i + 1, &[c]) {
                let after_ok = chars.get(end + 1).is_none_or(|n| !n.is_alphanumeric());
                if end > i + 1 && !chars[end - 1].is_whitespace() && after_ok {
                    flush(&mut buf, &mut runs);
                    runs.push((chars[i + 1..end].iter().collect(), Style::Italic));
                    i = end + 1;
                    continue;
                }
            }
        }
        // [text](url)
        if c == '[' {
            if let Some(close) = find(i + 1, &[']']) {
                if chars.get(close + 1) == Some(&'(') {
                    if let Some(paren) = find(close + 2, &[')']) {
                        flush(&mut buf, &mut runs);
                        runs.push((chars[i + 1..close].iter().collect(), Style::Link));
                        i = paren + 1;
                        continue;
                    }
                }
            }
        }
        buf.push(c);
        i += 1;
    }
    flush(&mut buf, &mut runs);
    runs
}

/// Word-wrap styled runs: the first line starts at `first` columns, the rest at `rest`.
fn wrap(runs: &[(String, Style)], first: usize, rest: usize, cols: usize, out: &mut Vec<Line>) {
    // Split into words that keep their trailing spaces.
    let mut words: Vec<(String, Style)> = Vec::new();
    for (text, style) in runs {
        let mut cur = String::new();
        for ch in text.chars() {
            cur.push(ch);
            if ch == ' ' {
                words.push((std::mem::take(&mut cur), *style));
            }
        }
        if !cur.is_empty() {
            words.push((cur, *style));
        }
    }
    let mut line = Line {
        indent: first,
        runs: Vec::new(),
    };
    let mut used = first;
    let push = |line: &mut Line, text: &str, style: Style| match line.runs.last_mut() {
        Some((t, s)) if *s == style => t.push_str(text),
        _ => line.runs.push((text.to_string(), style)),
    };
    for (word, style) in words {
        let w = word.trim_end().width();
        if used + w > cols && used > line.indent {
            trim_end(&mut line);
            out.push(std::mem::replace(
                &mut line,
                Line {
                    indent: rest,
                    runs: Vec::new(),
                },
            ));
            used = rest;
        }
        if used + w > cols {
            // A word longer than the line: break it by characters.
            for ch in word.chars() {
                let cw = ch.to_string().width();
                if used + cw > cols && used > line.indent {
                    out.push(std::mem::replace(
                        &mut line,
                        Line {
                            indent: rest,
                            runs: Vec::new(),
                        },
                    ));
                    used = rest;
                }
                push(&mut line, &ch.to_string(), style);
                used += cw;
            }
            continue;
        }
        push(&mut line, &word, style);
        used += word.width();
    }
    trim_end(&mut line);
    out.push(line);
}

fn trim_end(line: &mut Line) {
    if let Some((t, _)) = line.runs.last_mut() {
        let n = t.trim_end().len();
        t.truncate(n);
    }
}

/// Wrap an input value into lines of at most `cols` columns: char-index ranges
/// `[start, end)` per line, breaking after spaces where possible and at `\n`.
pub fn wrap_input(text: &str, cols: usize) -> Vec<(usize, usize)> {
    let cols = cols.max(4);
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut start = 0;
    let mut width = 0;
    let mut last_space: Option<usize> = None;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\n' {
            out.push((start, i));
            start = i + 1;
            width = 0;
            last_space = None;
            i += 1;
            continue;
        }
        let cw = c.to_string().width();
        if width + cw > cols && i > start {
            let brk = match last_space {
                Some(sp) if sp > start => sp + 1,
                _ => i,
            };
            out.push((start, brk));
            start = brk;
            width = chars[start..i].iter().map(|c| c.to_string().width()).sum();
            last_space = None;
            continue;
        }
        if c == ' ' {
            last_space = Some(i);
        }
        width += cw;
        i += 1;
    }
    out.push((start, chars.len()));
    out
}

/// The wrapped line holding `caret`.
pub fn caret_line(lines: &[(usize, usize)], caret: usize) -> usize {
    lines.iter().rposition(|&(s, _)| s <= caret).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(v: &[Line]) -> Vec<String> {
        v.iter()
            .map(|l| format!("{}{}", " ".repeat(l.indent), l.text()))
            .collect()
    }

    #[test]
    fn bold_italic_code_links() {
        let r = inline("**Phone notifications:** use `ntfy` and *maybe* [docs](https://x.y)");
        assert_eq!(r[0], ("Phone notifications:".into(), Style::Bold));
        assert!(r.contains(&("ntfy".into(), Style::Code)));
        assert!(r.contains(&("maybe".into(), Style::Italic)));
        assert!(r.contains(&("docs".into(), Style::Link)));
        let plain: String = r.iter().map(|(t, _)| t.as_str()).collect();
        assert!(!plain.contains('*') && !plain.contains('`') && !plain.contains("https"));
    }

    #[test]
    fn leaves_ordinary_symbols() {
        let r = inline("snake_case_name and 2 * 3 = 6");
        assert_eq!(
            r,
            vec![("snake_case_name and 2 * 3 = 6".into(), Style::Normal)]
        );
    }

    #[test]
    fn wraps_words_and_lists() {
        let l = layout(
            "1. **Text box not wrapping:** the input stays on one line\n- second",
            20,
        );
        let t = texts(&l);
        assert!(t[0].starts_with("1. Text box not"));
        assert!(t[1].starts_with("   ")); // hanging indent under the number
        assert!(t.iter().all(|s| s.width() <= 20), "{t:?}");
        assert_eq!(t.last().unwrap(), "• second");
    }

    #[test]
    fn breaks_long_words() {
        let l = layout(&"x".repeat(50), 20);
        assert_eq!(l.len(), 3);
        assert!(texts(&l).iter().all(|s| s.width() <= 20));
    }

    #[test]
    fn wraps_input_with_ranges() {
        let v = "hello world this is long";
        let l = wrap_input(v, 10);
        let parts: Vec<String> = l
            .iter()
            .map(|&(a, b)| v.chars().skip(a).take(b - a).collect())
            .collect();
        assert_eq!(parts, ["hello ", "world ", "this is ", "long"]);
        assert_eq!(caret_line(&l, 0), 0);
        assert_eq!(caret_line(&l, 7), 1);
        assert_eq!(caret_line(&l, v.chars().count()), 3);
        let n = wrap_input("a\nb", 10);
        assert_eq!(n, [(0, 1), (2, 3)]);
        assert_eq!(wrap_input("", 10), [(0, 0)]);
    }

    #[test]
    fn keeps_every_word() {
        let src = "send a notification to my phone and things";
        let l = layout(src, 12);
        let joined = texts(&l).join(" ");
        assert_eq!(
            joined.split_whitespace().collect::<Vec<_>>(),
            src.split_whitespace().collect::<Vec<_>>()
        );
    }
}
