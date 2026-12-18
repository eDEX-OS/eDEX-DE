//! A pure, incremental `text/event-stream` parser (the subset of the WHATWG rules the protocol uses:
//! `id`, `event`, `data` with multi-line data, comments such as `: ping`, and LF / CRLF / CR line
//! endings, also split across reads). `retry` and unknown fields are ignored.

/// One dispatched server-sent event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SseEvent {
    /// The `id:` given in this event's block, if any.
    pub id: Option<String>,
    /// The `event:` name; `"message"` when the block had none.
    pub event: String,
    /// The `data:` lines joined with `\n`.
    pub data: String,
}

/// Feed bytes as they arrive; complete events come out.
#[derive(Debug, Default)]
pub struct SseParser {
    /// Bytes of the current, unterminated line.
    line: Vec<u8>,
    /// The previous chunk ended in `\r`; a leading `\n` in the next chunk belongs to it.
    after_cr: bool,
    /// Whether the first line has been seen (a UTF-8 BOM there is dropped).
    started: bool,
    id: Option<String>,
    event: Option<String>,
    data: String,
    has_data: bool,
    last_event_id: Option<String>,
    comments: u64,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// The last event ID buffer (persists across events, as `Last-Event-ID` would send it).
    pub fn last_event_id(&self) -> Option<&str> {
        self.last_event_id.as_deref()
    }

    /// How many comment lines (pings) have been seen.
    pub fn comments(&self) -> u64 {
        self.comments
    }

    /// Parses `chunk` and returns the events it completed.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<SseEvent> {
        let mut out = Vec::new();
        for &b in chunk {
            if self.after_cr {
                self.after_cr = false;
                if b == b'\n' {
                    continue;
                }
            }
            match b {
                b'\n' => self.end_line(&mut out),
                b'\r' => {
                    self.after_cr = true;
                    self.end_line(&mut out);
                }
                _ => self.line.push(b),
            }
        }
        out
    }

    fn end_line(&mut self, out: &mut Vec<SseEvent>) {
        let raw = std::mem::take(&mut self.line);
        let mut line = String::from_utf8_lossy(&raw).into_owned();
        if !self.started {
            self.started = true;
            if let Some(rest) = line.strip_prefix('\u{feff}') {
                line = rest.to_string();
            }
        }
        self.process_line(&line, out);
    }

    fn process_line(&mut self, line: &str, out: &mut Vec<SseEvent>) {
        if line.is_empty() {
            self.dispatch(out);
            return;
        }
        if line.starts_with(':') {
            self.comments += 1;
            return;
        }
        let (field, value) = match line.find(':') {
            Some(i) => {
                let v = &line[i + 1..];
                (&line[..i], v.strip_prefix(' ').unwrap_or(v))
            }
            None => (line, ""),
        };
        match field {
            "event" => self.event = Some(value.to_string()),
            "data" => {
                if self.has_data {
                    self.data.push('\n');
                }
                self.data.push_str(value);
                self.has_data = true;
            }
            "id" if !value.contains('\0') => {
                self.id = Some(value.to_string());
                self.last_event_id = Some(value.to_string());
            }
            _ => {}
        }
    }

    fn dispatch(&mut self, out: &mut Vec<SseEvent>) {
        let id = self.id.take();
        let event = self.event.take();
        let has_data = std::mem::replace(&mut self.has_data, false);
        let data = std::mem::take(&mut self.data);
        if !has_data {
            return;
        }
        out.push(SseEvent {
            id,
            event: event
                .filter(|e| !e.is_empty())
                .unwrap_or_else(|| "message".into()),
            data,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(id: Option<&str>, event: &str, data: &str) -> SseEvent {
        SseEvent {
            id: id.map(Into::into),
            event: event.into(),
            data: data.into(),
        }
    }

    #[test]
    fn protocol_example() {
        let text = "id: 1043\nevent: tool_result\ndata: {\"id\":1043}\n\n\
                    event: text_delta\ndata: {\"kind\":\"text_delta\"}\n\n: ping\n\n";
        let mut p = SseParser::new();
        let evs = p.feed(text.as_bytes());
        assert_eq!(
            evs,
            vec![
                ev(Some("1043"), "tool_result", "{\"id\":1043}"),
                ev(None, "text_delta", "{\"kind\":\"text_delta\"}"),
            ]
        );
        assert_eq!(p.last_event_id(), Some("1043"));
        assert_eq!(p.comments(), 1);
    }

    #[test]
    fn multi_line_data_and_no_space() {
        let mut p = SseParser::new();
        let evs = p.feed(b"data:a\ndata: b\ndata\ndata:  c\n\n");
        assert_eq!(evs, vec![ev(None, "message", "a\nb\n\n c")]);
    }

    #[test]
    fn crlf_and_cr_endings_split_across_chunks() {
        let mut p = SseParser::new();
        let mut evs = p.feed(b"event: x\r");
        evs.extend(p.feed(b"\ndata: 1\r\n\r"));
        evs.extend(p.feed(b"\ndata: 2\r\r"));
        assert_eq!(evs, vec![ev(None, "x", "1"), ev(None, "message", "2")]);
    }

    #[test]
    fn byte_at_a_time() {
        let text = "id: 7\r\nevent: hello\r\ndata: {\"a\":\"é\"}\r\n\r\n";
        let mut p = SseParser::new();
        let mut evs = Vec::new();
        for b in text.as_bytes() {
            evs.extend(p.feed(std::slice::from_ref(b)));
        }
        assert_eq!(evs, vec![ev(Some("7"), "hello", "{\"a\":\"é\"}")]);
    }

    #[test]
    fn comments_only_and_empty_blocks_dispatch_nothing() {
        let mut p = SseParser::new();
        assert!(p.feed(b": ping\n\n: ping\n\n\n\nevent: x\n\n").is_empty());
        assert_eq!(p.comments(), 2);
        // The event name of a block without data does not leak into the next block.
        assert_eq!(p.feed(b"data: y\n\n"), vec![ev(None, "message", "y")]);
    }

    #[test]
    fn id_persists_and_nul_ignored_bom_stripped() {
        let mut p = SseParser::new();
        let evs = p.feed(
            "\u{feff}id: 1\n\nid: a\0b\ndata: z\n\nretry: 10\nfoo: bar\ndata: w\n\n".as_bytes(),
        );
        assert_eq!(
            evs,
            vec![ev(None, "message", "z"), ev(None, "message", "w")]
        );
        assert_eq!(p.last_event_id(), Some("1"));
    }

    #[test]
    fn incomplete_event_is_held() {
        let mut p = SseParser::new();
        assert!(p.feed(b"data: part").is_empty());
        assert!(p.feed(b"ial\n").is_empty());
        assert_eq!(p.feed(b"\n"), vec![ev(None, "message", "partial")]);
    }
}
