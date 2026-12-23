//! MJPEG streams: `multipart/x-mixed-replace`, as teta-wot serves a camera's, each part one
//! frame, a JPEG. teta-wot writes each part as `--frame`, its `Content-Type`, a blank line
//! and the JPEG, with no `Content-Length`, and never a closing delimiter.
//!
//! Ported from P1.10's `web/src/api/mjpeg.ts`.

use crate::Body;
use crate::error::{Error, Result};
use bytes::{Bytes, BytesMut};
use std::collections::VecDeque;

const CRLF: &[u8] = b"\r\n";
const HEADERS_END: &[u8] = b"\r\n\r\n";

/// The boundary a `multipart/x-mixed-replace` content type names, if it is one.
pub fn boundary(content_type: Option<&str>) -> Option<String> {
    let mut parts = content_type?.split(';').map(str::trim);
    let media_type = parts.next()?;
    if !media_type.eq_ignore_ascii_case(crate::td::MJPEG) {
        return None;
    }
    parts.find_map(|parameter| {
        let (name, value) = parameter.split_once('=')?;
        let value = value.trim();
        let value = (value.strip_prefix('"').and_then(|v| v.strip_suffix('"'))).unwrap_or(value);
        (name.trim().eq_ignore_ascii_case("boundary") && !value.is_empty())
            .then(|| value.to_owned())
    })
}

/// Where the parser is in a part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Boundary,
    Headers,
    Body,
}

/// Reads the parts of a multipart stream from its bytes, in chunks that may split it
/// anywhere, a boundary included. Anything before the first boundary is skipped, and
/// `--boundary--` ends it.
///
/// A part ends after its `Content-Length`, if it has one, or else at the next boundary. A JPEG
/// part with no length is handed on as soon as its bytes end with the JPEG end-of-image
/// marker: waiting for the next boundary would hold every frame back until the next began.
#[derive(Debug)]
pub struct Parser {
    delimiter: Vec<u8>,
    next_part: Vec<u8>,
    buffer: BytesMut,
    state: State,
    length: Option<usize>,
    jpeg: bool,
    /// How much of the body has been searched for the next boundary.
    searched: usize,
    ended: bool,
}

impl Parser {
    /// A parser of a stream whose parts `boundary` separates.
    pub fn new(boundary: &str) -> Self {
        Self {
            delimiter: format!("--{boundary}").into_bytes(),
            next_part: format!("\r\n--{boundary}").into_bytes(),
            buffer: BytesMut::new(),
            state: State::Boundary,
            length: None,
            jpeg: false,
            searched: 0,
            ended: false,
        }
    }

    /// Whether the stream's closing delimiter has come.
    pub fn has_ended(&self) -> bool {
        self.ended
    }

    /// Takes in the stream's next bytes: the parts they complete.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<Bytes> {
        let mut parts = Vec::new();
        if self.ended {
            return parts;
        }
        self.buffer.extend_from_slice(chunk);
        loop {
            if self.state == State::Boundary {
                let at = find(&self.buffer, &self.delimiter, 0);
                let line_end =
                    at.and_then(|at| find(&self.buffer, CRLF, at + self.delimiter.len()));
                let Some(line_end) = line_end else {
                    if at.is_none() {
                        // What may be the start of a delimiter is kept.
                        let keep = self.delimiter.len().min(self.buffer.len());
                        let _ = self.buffer.split_to(self.buffer.len() - keep);
                    }
                    break;
                };
                let after = at.unwrap_or_default() + self.delimiter.len();
                if self.buffer.get(after..after + 2) == Some(b"--") {
                    self.ended = true;
                    self.buffer.clear();
                    break;
                }
                let _ = self.buffer.split_to(line_end + CRLF.len());
                self.state = State::Headers;
            }
            if self.state == State::Headers {
                let headers = if self.buffer.starts_with(CRLF) {
                    // No headers: the blank line comes first.
                    let _ = self.buffer.split_to(CRLF.len());
                    String::new()
                } else {
                    let Some(end) = find(&self.buffer, HEADERS_END, 0) else {
                        break;
                    };
                    let headers = self.buffer.split_to(end);
                    let _ = self.buffer.split_to(HEADERS_END.len());
                    String::from_utf8_lossy(&headers).into_owned()
                };
                self.length = header(&headers, "content-length").and_then(|v| v.parse().ok());
                self.jpeg = header(&headers, "content-type").is_some_and(|v| {
                    let media_type = v.split(';').next().unwrap_or_default().trim();
                    media_type.eq_ignore_ascii_case("image/jpeg")
                });
                self.state = State::Body;
                self.searched = 0;
            }
            if let Some(length) = self.length {
                if self.buffer.len() < length {
                    break;
                }
                parts.push(self.buffer.split_to(length).freeze());
                self.state = State::Boundary;
                self.length = None;
                continue;
            }
            if let Some(at) = find(&self.buffer, &self.next_part, self.searched) {
                parts.push(self.buffer.split_to(at).freeze());
                self.state = State::Boundary;
                continue;
            }
            if let Some(end) = self.jpeg.then(|| jpeg_end(&self.buffer)).flatten() {
                parts.push(self.buffer.split_to(end).freeze());
                self.state = State::Boundary;
                continue;
            }
            self.searched = (self.buffer.len() + 1).saturating_sub(self.next_part.len());
            break;
        }
        parts
    }
}

/// The frames of an MJPEG stream, as they come.
#[derive(Debug)]
pub struct Frames {
    body: Body,
    parser: Parser,
    ready: VecDeque<Bytes>,
}

impl Frames {
    /// The frames of `body`, whose content type must name its boundary.
    pub(crate) fn new(body: Body) -> Result<Self> {
        let Some(boundary) = boundary(body.content_type()) else {
            let said = body.content_type().unwrap_or("none").to_owned();
            let message = format!("a content type of {said}, not an MJPEG stream's");
            return Err(Error::malformed(message).of_call(body.call()));
        };
        Ok(Self {
            body,
            parser: Parser::new(&boundary),
            ready: VecDeque::new(),
        })
    }

    /// The next frame, or `None` once the stream has ended.
    pub async fn next(&mut self) -> Result<Option<Bytes>> {
        loop {
            if let Some(frame) = self.ready.pop_front() {
                return Ok(Some(frame));
            }
            if self.parser.has_ended() {
                return Ok(None);
            }
            match self.body.chunk().await? {
                Some(chunk) => self.ready.extend(self.parser.push(&chunk)),
                None => return Ok(None),
            }
        }
    }
}

/// Where `pattern` first is in `bytes`, at or after `from`.
fn find(bytes: &[u8], pattern: &[u8], from: usize) -> Option<usize> {
    let rest = bytes.get(from..)?;
    let found = rest
        .windows(pattern.len())
        .position(|window| window == pattern);
    found.map(|at| at + from)
}

/// The value of the header `name` among `headers`, its case ignored.
fn header<'a>(headers: &'a str, name: &str) -> Option<&'a str> {
    headers.split("\r\n").find_map(|line| {
        let (field, value) = line.split_once(':')?;
        field
            .trim()
            .eq_ignore_ascii_case(name)
            .then(|| value.trim())
    })
}

/// Where a JPEG at the start of `bytes` ends, if they end with it: with its end-of-image
/// marker, and perhaps the CRLF before a boundary.
fn jpeg_end(bytes: &[u8]) -> Option<usize> {
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let end = if bytes.ends_with(CRLF) {
        bytes.len() - CRLF.len()
    } else {
        bytes.len()
    };
    (end >= 4 && bytes[..end].ends_with(&[0xFF, 0xD9])).then_some(end)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A JPEG of `n` bytes in all: its start, `n - 4` bytes of `fill`, and its end.
    fn jpeg(n: usize, fill: u8) -> Vec<u8> {
        let mut bytes = vec![0xFF, 0xD8];
        bytes.extend(std::iter::repeat_n(fill, n - 4));
        bytes.extend([0xFF, 0xD9]);
        bytes
    }

    /// The parts of `stream` cut into chunks of `size` bytes.
    fn cut(stream: &[u8], size: usize, boundary: &str) -> Vec<Bytes> {
        let mut parser = Parser::new(boundary);
        stream.chunks(size).flat_map(|c| parser.push(c)).collect()
    }

    #[test]
    fn teta_wot_s_frames_are_read_however_the_stream_is_cut() {
        let frames = [jpeg(40, 0x11), jpeg(4, 0), jpeg(33, b'-')];
        let mut stream = b"preamble\r\n".to_vec();
        for frame in &frames {
            stream.extend(b"--frame\r\nContent-Type: image/jpeg\r\n\r\n");
            stream.extend(frame);
            stream.extend(b"\r\n");
        }
        for size in 1..=stream.len() {
            let got = cut(&stream, size, "frame");
            assert_eq!(got, frames, "in chunks of {size}");
        }
    }

    #[test]
    fn a_part_ends_at_its_length_else_the_next_boundary_and_the_stream_at_its_close() {
        let mut stream = b"--b\r\nContent-Length: 5\r\n\r\n\r\n--b\r\n--b\r\n".to_vec();
        stream.extend(b"\r\nno headers\r\n--b\r\nContent-Type: text/plain\r\n\r\n\xFF\xD8x\xFF\xD9\r\n--b--\r\n--b\r\n\r\nafter");
        for size in 1..=stream.len() {
            let got = cut(&stream, size, "b");
            // The first part's five bytes look like a boundary, and are not one.
            let want: [&[u8]; 3] = [b"\r\n--b", b"no headers", b"\xFF\xD8x\xFF\xD9"];
            assert_eq!(got, want, "in chunks of {size}");
        }
    }

    #[test]
    fn only_a_multipart_replace_names_a_boundary() {
        let of = |t: &str| boundary(Some(t));
        assert_eq!(
            of("multipart/x-mixed-replace; boundary=frame").as_deref(),
            Some("frame")
        );
        assert_eq!(
            of("Multipart/X-Mixed-Replace;charset=x; BOUNDARY=\"a b\"").as_deref(),
            Some("a b")
        );
        assert_eq!(of("multipart/x-mixed-replace"), None);
        assert_eq!(of("multipart/x-mixed-replace; boundary="), None);
        assert_eq!(of("text/html; boundary=frame"), None);
        assert_eq!(boundary(None), None);
    }
}
