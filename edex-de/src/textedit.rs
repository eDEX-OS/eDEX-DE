//! Single-line text editing shared by every eDEX text box (settings fields, launcher, Aetheris
//! composer): caret, selection, word jumps, and clipboard keys.

use platform::KeyInput;
use xkbcommon::xkb::keysyms as ks;

/// Caret and selection anchor, as char indices into the value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cursor {
    pub caret: usize,
    pub anchor: Option<usize>,
}

/// What a key did.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Text changed.
    Changed,
    /// Only the caret/selection moved.
    Moved,
    /// Copy this text to the clipboard.
    Copy(String),
    /// Copy this text to the clipboard; the selection was removed.
    Cut(String),
    /// Ask the clipboard for text (it arrives through [`insert`]).
    Paste,
    /// Not an editing key (Enter, Tab, Escape, …): the caller handles it.
    Unhandled,
}

fn len(s: &str) -> usize {
    s.chars().count()
}

fn byte(s: &str, i: usize) -> usize {
    s.char_indices().nth(i).map(|(b, _)| b).unwrap_or(s.len())
}

impl Cursor {
    /// The selected range (start, end) if any.
    pub fn selection(&self) -> Option<(usize, usize)> {
        let a = self.anchor?;
        (a != self.caret).then(|| (a.min(self.caret), a.max(self.caret)))
    }

    fn clamp(&mut self, value: &str) {
        let n = len(value);
        self.caret = self.caret.min(n);
        if let Some(a) = self.anchor {
            self.anchor = Some(a.min(n));
        }
    }

    fn delete_selection(&mut self, value: &mut String) -> Option<String> {
        let (a, b) = self.selection()?;
        let (ba, bb) = (byte(value, a), byte(value, b));
        let cut = value[ba..bb].to_string();
        value.replace_range(ba..bb, "");
        self.caret = a;
        self.anchor = None;
        Some(cut)
    }
}

/// Insert `text` at the caret, replacing the selection.
pub fn insert(value: &mut String, cur: &mut Cursor, text: &str) {
    cur.clamp(value);
    cur.delete_selection(value);
    // Newlines and tabs are kept for multi-line editors (chat composer, notes); single-line
    // fields filter pasted text before it gets here.
    let text: String = text
        .chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .collect();
    let b = byte(value, cur.caret);
    value.insert_str(b, &text);
    cur.caret += len(&text);
}

fn word_left(value: &str, from: usize) -> usize {
    let chars: Vec<char> = value.chars().collect();
    let mut i = from.min(chars.len());
    while i > 0 && !chars[i - 1].is_alphanumeric() {
        i -= 1;
    }
    while i > 0 && chars[i - 1].is_alphanumeric() {
        i -= 1;
    }
    i
}

fn word_right(value: &str, from: usize) -> usize {
    let chars: Vec<char> = value.chars().collect();
    let mut i = from.min(chars.len());
    while i < chars.len() && !chars[i].is_alphanumeric() {
        i += 1;
    }
    while i < chars.len() && chars[i].is_alphanumeric() {
        i += 1;
    }
    i
}

/// Char index of the start of the line holding `at` (just after the previous newline).
fn line_start(value: &str, at: usize) -> usize {
    value
        .chars()
        .take(at)
        .enumerate()
        .filter(|(_, c)| *c == '\n')
        .last()
        .map_or(0, |(i, _)| i + 1)
}

/// Char index of the end of the line holding `at` (the next newline, or the end of the text).
fn line_end(value: &str, at: usize) -> usize {
    value
        .chars()
        .enumerate()
        .skip(at)
        .find(|(_, c)| *c == '\n')
        .map_or(len(value), |(i, _)| i)
}

/// Apply an editing key.
pub fn key(value: &mut String, cur: &mut Cursor, key: &KeyInput) -> Outcome {
    cur.clamp(value);
    let m = key.modifiers;
    let n = len(value);
    let move_to = |cur: &mut Cursor, to: usize| {
        if m.shift {
            if cur.anchor.is_none() {
                cur.anchor = Some(cur.caret);
            }
        } else {
            cur.anchor = None;
        }
        cur.caret = to;
        Outcome::Moved
    };
    match key.keysym {
        ks::KEY_Left | ks::KEY_KP_Left => {
            let to = if m.ctrl {
                word_left(value, cur.caret)
            } else if !m.shift && cur.selection().is_some() {
                cur.selection().map(|s| s.0).unwrap_or(0)
            } else {
                cur.caret.saturating_sub(1)
            };
            move_to(cur, to)
        }
        ks::KEY_Right | ks::KEY_KP_Right => {
            let to = if m.ctrl {
                word_right(value, cur.caret)
            } else if !m.shift && cur.selection().is_some() {
                cur.selection().map(|s| s.1).unwrap_or(n)
            } else {
                (cur.caret + 1).min(n)
            };
            move_to(cur, to)
        }
        // Home/End: the start/end of the caret's line (the whole value in single-line fields);
        // Ctrl+Home/End: the start/end of the text.
        ks::KEY_Home | ks::KEY_KP_Home => {
            let to = if m.ctrl {
                0
            } else {
                line_start(value, cur.caret)
            };
            move_to(cur, to)
        }
        ks::KEY_End | ks::KEY_KP_End => {
            let to = if m.ctrl {
                n
            } else {
                line_end(value, cur.caret)
            };
            move_to(cur, to)
        }
        ks::KEY_BackSpace => {
            if cur.delete_selection(value).is_none() {
                let from = if m.ctrl {
                    word_left(value, cur.caret)
                } else {
                    cur.caret.saturating_sub(1)
                };
                let (a, b) = (byte(value, from), byte(value, cur.caret));
                value.replace_range(a..b, "");
                cur.caret = from;
            }
            Outcome::Changed
        }
        ks::KEY_Delete | ks::KEY_KP_Delete => {
            if cur.delete_selection(value).is_none() {
                let to = if m.ctrl {
                    word_right(value, cur.caret)
                } else {
                    (cur.caret + 1).min(n)
                };
                let (a, b) = (byte(value, cur.caret), byte(value, to));
                value.replace_range(a..b, "");
            }
            Outcome::Changed
        }
        ks::KEY_a | ks::KEY_A if m.ctrl => {
            cur.anchor = Some(0);
            cur.caret = n;
            Outcome::Moved
        }
        ks::KEY_c | ks::KEY_C | ks::KEY_Insert if m.ctrl => {
            let text = match cur.selection() {
                Some((a, b)) => value.chars().skip(a).take(b - a).collect(),
                None => value.clone(),
            };
            Outcome::Copy(text)
        }
        ks::KEY_x | ks::KEY_X if m.ctrl => match cur.delete_selection(value) {
            Some(t) => Outcome::Cut(t),
            None => {
                let all = std::mem::take(value);
                cur.caret = 0;
                Outcome::Cut(all)
            }
        },
        ks::KEY_v | ks::KEY_V if m.ctrl => Outcome::Paste,
        ks::KEY_Insert if m.shift => Outcome::Paste,
        _ => match key.text.as_deref() {
            Some(t) if !m.ctrl && !m.alt && !t.is_empty() && !t.chars().any(|c| c.is_control()) => {
                insert(value, cur, t);
                Outcome::Changed
            }
            _ => Outcome::Unhandled,
        },
    }
}

/// Caret index for a click at `x` (pixels from the text start) with `char_w` per character.
pub fn index_at(value: &str, x: f32, char_w: f32) -> usize {
    if char_w <= 0.0 {
        return len(value);
    }
    let w = |_c: char| char_w;
    let mut acc = 0.0;
    for (i, c) in value.chars().enumerate() {
        let cw = w(c);
        if x < acc + cw / 2.0 {
            return i;
        }
        acc += cw;
    }
    len(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use platform::Modifiers;

    fn k(sym: u32, text: Option<&str>, ctrl: bool, shift: bool) -> KeyInput {
        KeyInput {
            keysym: sym,
            text: text.map(String::from),
            modifiers: Modifiers {
                ctrl,
                shift,
                ..Default::default()
            },
            raw_code: 0,
            pressed: true,
            repeat: false,
        }
    }

    #[test]
    fn arrows_selection_and_clipboard() {
        let mut v = "hello world".to_string();
        let mut c = Cursor {
            caret: v.chars().count(),
            anchor: None,
        };
        key(&mut v, &mut c, &k(ks::KEY_Left, None, true, false));
        assert_eq!(c.caret, 6);
        key(&mut v, &mut c, &k(ks::KEY_Right, None, false, true));
        key(&mut v, &mut c, &k(ks::KEY_Right, None, false, true));
        assert_eq!(c.selection(), Some((6, 8)));
        assert_eq!(
            key(&mut v, &mut c, &k(ks::KEY_c, None, true, false)),
            Outcome::Copy("wo".into())
        );
        assert_eq!(
            key(&mut v, &mut c, &k(ks::KEY_x, None, true, false)),
            Outcome::Cut("wo".into())
        );
        assert_eq!(v, "hello rld");
        insert(&mut v, &mut c, "WO");
        assert_eq!(v, "hello WOrld");
        key(&mut v, &mut c, &k(ks::KEY_Home, None, false, false));
        key(&mut v, &mut c, &k(0, Some(">"), false, false));
        assert_eq!(v, ">hello WOrld");
        key(&mut v, &mut c, &k(ks::KEY_a, None, true, false));
        key(&mut v, &mut c, &k(ks::KEY_BackSpace, None, false, false));
        assert!(v.is_empty());
        assert_eq!(
            key(&mut v, &mut c, &k(ks::KEY_v, None, true, false)),
            Outcome::Paste
        );
        assert_eq!(
            key(&mut v, &mut c, &k(ks::KEY_Return, None, false, false)),
            Outcome::Unhandled
        );
    }

    #[test]
    fn home_end_stay_on_the_caret_line() {
        // Multi-line editors (notes, chat composer): Home/End must not jump to the whole text's
        // start/end, and multibyte text must not throw the indices off.
        let mut v = "héllo\nwörld ✓\nend".to_string();
        let mut c = Cursor {
            caret: 9, // inside "wörld"
            anchor: None,
        };
        key(&mut v, &mut c, &k(ks::KEY_Home, None, false, false));
        assert_eq!(c.caret, 6);
        key(&mut v, &mut c, &k(ks::KEY_End, None, false, true));
        assert_eq!(c.selection(), Some((6, 13)));
        assert_eq!(
            key(&mut v, &mut c, &k(ks::KEY_c, None, true, false)),
            Outcome::Copy("wörld ✓".into())
        );
        key(&mut v, &mut c, &k(ks::KEY_End, None, true, false));
        assert_eq!(c.caret, v.chars().count());
        key(&mut v, &mut c, &k(ks::KEY_Home, None, false, false));
        assert_eq!(c.caret, 14);
        key(&mut v, &mut c, &k(ks::KEY_Home, None, true, false));
        assert_eq!(c.caret, 0);
        // Single-line values behave as before.
        let mut s = "abc".to_string();
        let mut c = Cursor {
            caret: 1,
            anchor: None,
        };
        key(&mut s, &mut c, &k(ks::KEY_End, None, false, false));
        assert_eq!(c.caret, 3);
        key(&mut s, &mut c, &k(ks::KEY_Home, None, false, false));
        assert_eq!(c.caret, 0);
    }

    #[test]
    fn multibyte_deletes_and_word_jumps() {
        let mut v = "naïve café 日本語".to_string();
        let mut c = Cursor {
            caret: v.chars().count(),
            anchor: None,
        };
        key(&mut v, &mut c, &k(ks::KEY_BackSpace, None, false, false));
        assert_eq!(v, "naïve café 日本");
        key(&mut v, &mut c, &k(ks::KEY_BackSpace, None, true, false));
        assert_eq!(v, "naïve café ");
        key(&mut v, &mut c, &k(ks::KEY_Home, None, false, false));
        key(&mut v, &mut c, &k(ks::KEY_Right, None, true, false));
        assert_eq!(c.caret, 5);
        key(&mut v, &mut c, &k(ks::KEY_Delete, None, true, false));
        assert_eq!(v, "naïve ");
    }

    #[test]
    fn click_positions() {
        assert_eq!(index_at("abcd", 0.0, 10.0), 0);
        assert_eq!(index_at("abcd", 16.0, 10.0), 2);
        assert_eq!(index_at("abcd", 99.0, 10.0), 4);
    }
}
