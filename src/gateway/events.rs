//! Just enough of the event stream format to find messages in it.

use axum::http::{HeaderMap, header};

pub fn is_event_stream(headers: &HeaderMap) -> bool {
    let kind = headers.get(header::CONTENT_TYPE).and_then(|kind| kind.to_str().ok());
    kind.is_some_and(|kind| kind.starts_with("text/event-stream"))
}

/// Where the first event ends: after an empty line.
pub fn end(buffer: &[u8]) -> Option<usize> {
    let mut start = 0;
    for (end, _) in buffer.iter().enumerate().filter(|(_, byte)| **byte == b'\n') {
        if matches!(&buffer[start..end], b"" | b"\r") {
            return Some(end + 1);
        }
        start = end + 1;
    }
    None
}

pub fn lines(event: &[u8]) -> impl Iterator<Item = &[u8]> {
    event.split_inclusive(|&byte| byte == b'\n')
}

pub fn is_data(line: &[u8]) -> bool {
    line.starts_with(b"data:")
}

/// An event can spread its data over several lines, which belong together.
pub fn data(event: &[u8]) -> Vec<u8> {
    let parts: Vec<_> = lines(event).filter(|line| is_data(line)).map(|line| line["data:".len()..].trim_ascii()).collect();
    parts.join(&b'\n')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_end_with_an_empty_line() {
        assert_eq!(end(b"data: 1\n\ndata: 2\n\n"), Some(9));
        assert_eq!(end(b"data: 1\r\n\r\nx"), Some(11));
        assert_eq!(end(b"data: 1\ndata: 2\n"), None);
    }

    #[test]
    fn data_can_span_lines() {
        assert_eq!(data(b"id: 1\r\ndata: a\r\ndata:b\r\n\r\n"), b"a\nb");
        assert_eq!(data(b": comment\n\n"), b"");
    }
}
