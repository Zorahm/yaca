//! Parsing of `text/event-stream`.
//!
//! Our own, not a library: we need exactly one piece of the spec — accumulating
//! `data:` lines up to an empty line — and a dependency would bring its own
//! error model on top of ours.

const MAX_SSE_BUFFER_BYTES: usize = 16 * 1024 * 1024;

/// Incremental decoder. Feed it chunks of bytes and take the finished payloads.
/// A chunk boundary in the middle of a line or of a UTF-8 sequence is survived.
#[derive(Debug, Default)]
pub struct SseDecoder {
    /// Raw bytes not yet assembled into a completed event.
    buf: Vec<u8>,
    /// Start of unconsumed bytes inside `buf`.
    cursor: usize,
    /// Offset where separator scanning should resume on the next push.
    scan_from: usize,
}

impl SseDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the content of the `data` field for each completed event.
    /// Comments (`:`) and service fields are discarded.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        let pending = self.buf.len().saturating_sub(self.cursor);
        if pending.saturating_add(bytes.len()) > MAX_SSE_BUFFER_BYTES {
            self.buf.clear();
            self.cursor = 0;
            self.scan_from = 0;
            if bytes.len() > MAX_SSE_BUFFER_BYTES {
                return Vec::new();
            }
        }
        self.buf.extend_from_slice(bytes);

        let mut out = Vec::new();
        while let Some((end_offset, sep_len)) =
            find_separator(&self.buf[self.cursor..], self.scan_from.saturating_sub(self.cursor))
        {
            let event_end = self.cursor + end_offset;
            let block = String::from_utf8_lossy(&self.buf[self.cursor..event_end]).into_owned();
            self.cursor = event_end + sep_len;
            self.scan_from = self.cursor;
            if let Some(data) = extract_data(&block) {
                out.push(data);
            }
        }
        self.scan_from = self.buf.len().saturating_sub(3).max(self.cursor);
        if self.cursor == self.buf.len() {
            self.buf.clear();
            self.cursor = 0;
            self.scan_from = 0;
        } else if self.cursor >= 64 * 1024 && self.cursor * 2 >= self.buf.len() {
            let consumed = self.cursor;
            self.buf.drain(..consumed);
            self.cursor = 0;
            self.scan_from = self.scan_from.saturating_sub(consumed);
        }
        out
    }
}

/// Position and length of the event separator: `\n\n` or `\r\n\r\n`,
/// scanning from `start` so repeated pushes stay O(N) total.
fn find_separator(buf: &[u8], start: usize) -> Option<(usize, usize)> {
    let mut i = start;
    while i + 1 < buf.len() {
        if buf[i] == b'\n' && buf[i + 1] == b'\n' {
            return Some((i, 2));
        }
        if i + 3 < buf.len()
            && buf[i] == b'\r'
            && buf[i + 1] == b'\n'
            && buf[i + 2] == b'\r'
            && buf[i + 3] == b'\n'
        {
            return Some((i, 4));
        }
        i += 1;
    }
    None
}

fn extract_data(block: &str) -> Option<String> {
    let mut data: Vec<&str> = Vec::new();
    for line in block.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() || line.starts_with(':') {
            continue;
        }
        let Some(rest) = line.strip_prefix("data:") else {
            continue;
        };
        data.push(rest.strip_prefix(' ').unwrap_or(rest));
    }
    if data.is_empty() {
        None
    } else {
        Some(data.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yields_an_event_only_after_a_blank_line() {
        let mut d = SseDecoder::new();
        assert!(d.push(b"event: ping\ndata: {\"a\":1}").is_empty());
        assert_eq!(d.push(b"\n\n"), vec![r#"{"a":1}"#]);
    }

    #[test]
    fn several_events_from_one_chunk() {
        let mut d = SseDecoder::new();
        let got = d.push(b"data: one\n\ndata: two\n\n");
        assert_eq!(got, vec!["one", "two"]);
    }

    #[test]
    fn survives_a_split_inside_a_multibyte_character() {
        let mut d = SseDecoder::new();
        let payload = "data: привет\n\n".as_bytes();
        let (head, tail) = payload.split_at(9); // cut inside a multibyte character
        assert!(d.push(head).is_empty());
        assert_eq!(d.push(tail), vec!["привет"]);
    }

    #[test]
    fn understands_crlf() {
        let mut d = SseDecoder::new();
        assert_eq!(d.push(b"data: x\r\n\r\n"), vec!["x"]);
    }

    #[test]
    fn comments_are_dropped() {
        let mut d = SseDecoder::new();
        assert!(d.push(b": keep-alive\n\n").is_empty());
    }
}
