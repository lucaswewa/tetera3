//! Server-sent events (`text/event-stream`), read as the HTML standard describes, from an
//! answer's body in chunks that may split it anywhere, a CRLF included. teta-wot sends a
//! property's value or an event's data as JSON in each event's `data`; the streams of all of a
//! Thing's properties, or all its events, name each event by its affordance, and give it an
//! `id`, the time it happened. Its keep-alives are comments, which are skipped.
//!
//! Ported from P1.10's `web/src/api/sse.ts`.

use crate::Body;
use crate::error::{Error, Result};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::VecDeque;
use std::marker::PhantomData;

/// The byte-order mark a stream may begin with.
const BOM: &[u8] = b"\xEF\xBB\xBF";

/// One event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// Its name: `message` unless the server named it, as teta-wot names a Thing's by its
    /// affordance.
    pub event: String,
    /// Its data, its lines joined by `\n`.
    pub data: String,
    /// The last ID the stream gave, empty if none.
    pub id: String,
}

/// Reads events from a stream's bytes, as they come.
#[derive(Debug)]
pub struct Parser {
    /// Bytes not yet in a line: a line's start, or a CR that may be half of a CRLF.
    buffer: Vec<u8>,
    /// Whether the stream's first bytes, and so its byte-order mark, are still to come.
    first: bool,
    event: String,
    data: Vec<String>,
    id: String,
}

impl Default for Parser {
    fn default() -> Self {
        Self::new()
    }
}

impl Parser {
    /// A parser at the start of a stream.
    pub fn new() -> Self {
        Self {
            buffer: Vec::new(),
            first: true,
            event: String::new(),
            data: Vec::new(),
            id: String::new(),
        }
    }

    /// Takes in the stream's next bytes: the events they complete.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<Event> {
        self.buffer.extend_from_slice(chunk);
        if self.first {
            if self.buffer.len() < BOM.len() && BOM.starts_with(&self.buffer) {
                return Vec::new();
            }
            if self.buffer.starts_with(BOM) {
                self.buffer.drain(..BOM.len());
            }
            self.first = false;
        }
        let mut events = Vec::new();
        let mut start = 0;
        let mut at = 0;
        while at < self.buffer.len() {
            let next = match self.buffer[at] {
                b'\n' => at + 1,
                // A CR at the end may be half of a CRLF: it is kept until the next chunk.
                b'\r' if at + 1 == self.buffer.len() => break,
                b'\r' if self.buffer[at + 1] == b'\n' => at + 2,
                b'\r' => at + 1,
                _ => {
                    at += 1;
                    continue;
                }
            };
            // Lines end at ASCII bytes, so none splits a character.
            let line = String::from_utf8_lossy(&self.buffer[start..at]).into_owned();
            events.extend(self.take(&line));
            start = next;
            at = next;
        }
        self.buffer.drain(..start);
        events
    }

    /// The stream has ended: the event a kept CR completes, if any. An event whose blank line
    /// never came is dropped, as the standard has it.
    pub fn finish(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        if self.buffer.ends_with(b"\r") {
            let line = String::from_utf8_lossy(&self.buffer[..self.buffer.len() - 1]);
            let line = line.into_owned();
            events.extend(self.take(&line));
        }
        self.buffer.clear();
        events
    }

    /// Takes in one line: the event it completes, if any.
    fn take(&mut self, line: &str) -> Option<Event> {
        if line.is_empty() {
            let event = std::mem::take(&mut self.event);
            let data = std::mem::take(&mut self.data);
            if data.is_empty() {
                return None;
            }
            return Some(Event {
                event: if event.is_empty() {
                    "message".to_owned()
                } else {
                    event
                },
                data: data.join("\n"),
                id: self.id.clone(),
            });
        }
        if line.starts_with(':') {
            return None;
        }
        let (field, value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (line, ""),
        };
        match field {
            "data" => self.data.push(value.to_owned()),
            "event" => self.event = value.to_owned(),
            "id" if !value.contains('\0') => self.id = value.to_owned(),
            _ => {}
        }
        None
    }
}

/// The events of a stream, as they come.
#[derive(Debug)]
pub struct EventStream {
    body: Body,
    parser: Parser,
    ready: VecDeque<Event>,
    ended: bool,
}

impl EventStream {
    pub(crate) fn new(body: Body) -> Self {
        Self {
            body,
            parser: Parser::new(),
            ready: VecDeque::new(),
            ended: false,
        }
    }

    /// The call that opened it, as `GET /api/v1/stage/position`.
    pub fn call(&self) -> &str {
        self.body.call()
    }

    /// The next event, or `None` once the stream has ended.
    pub async fn next(&mut self) -> Result<Option<Event>> {
        loop {
            if let Some(event) = self.ready.pop_front() {
                return Ok(Some(event));
            }
            if self.ended {
                return Ok(None);
            }
            match self.body.chunk().await? {
                Some(chunk) => self.ready.extend(self.parser.push(&chunk)),
                None => {
                    self.ended = true;
                    self.ready.extend(self.parser.finish());
                }
            }
        }
    }

    /// The error for a stream that ended before what was waited for came.
    fn ended_first(&self) -> Error {
        Error::network("the stream ended before what was waited for came").of_call(self.call())
    }
}

/// A property's values, or an event's data, each read as JSON into `T`.
#[derive(Debug)]
pub struct Values<T> {
    events: EventStream,
    of: PhantomData<fn() -> T>,
}

impl<T: DeserializeOwned> Values<T> {
    pub(crate) fn new(events: EventStream) -> Self {
        Self {
            events,
            of: PhantomData,
        }
    }

    /// The next value, or `None` once the stream has ended. One that isn't a `T` is the
    /// server's error.
    pub async fn next(&mut self) -> Result<Option<T>> {
        let Some(event) = self.events.next().await? else {
            return Ok(None);
        };
        serde_json::from_str(&event.data).map(Some).map_err(|e| {
            let message = format!("{e}, in `{}`", event.data);
            Error::malformed(message).of_call(self.events.call())
        })
    }

    /// The first value that passes `check`; the stream's ending first is an error.
    pub async fn until(&mut self, mut check: impl FnMut(&T) -> bool) -> Result<T> {
        loop {
            match self.next().await? {
                Some(value) if check(&value) => return Ok(value),
                Some(_) => {}
                None => return Err(self.events.ended_first()),
            }
        }
    }

    /// The events underneath, for their names and IDs.
    pub fn into_events(self) -> EventStream {
        self.events
    }
}

/// A Thing's properties' values, or its events' data, each named by its affordance.
#[derive(Debug)]
pub struct Named {
    events: EventStream,
}

impl Named {
    pub(crate) fn new(events: EventStream) -> Self {
        Self { events }
    }

    /// The next affordance's name and value, or `None` once the stream has ended.
    pub async fn next(&mut self) -> Result<Option<(String, Value)>> {
        let Some(event) = self.events.next().await? else {
            return Ok(None);
        };
        match serde_json::from_str(&event.data) {
            Ok(value) => Ok(Some((event.event, value))),
            Err(e) => {
                let message = format!("{e}, in `{}`", event.data);
                Err(Error::malformed(message).of_call(self.events.call()))
            }
        }
    }

    /// The first name and value that pass `check`; the stream's ending first is an error.
    pub async fn until(
        &mut self,
        mut check: impl FnMut(&str, &Value) -> bool,
    ) -> Result<(String, Value)> {
        loop {
            match self.next().await? {
                Some((name, value)) if check(&name, &value) => return Ok((name, value)),
                Some(_) => {}
                None => return Err(self.events.ended_first()),
            }
        }
    }

    /// The events underneath, for their IDs.
    pub fn into_events(self) -> EventStream {
        self.events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The events of `stream` cut into chunks of `size` bytes.
    fn cut(stream: &[u8], size: usize) -> Vec<Event> {
        let mut parser = Parser::new();
        let mut events: Vec<Event> = stream.chunks(size).flat_map(|c| parser.push(c)).collect();
        events.extend(parser.finish());
        events
    }

    fn event(name: &str, data: &str, id: &str) -> Event {
        Event {
            event: name.to_owned(),
            data: data.to_owned(),
            id: id.to_owned(),
        }
    }

    #[test]
    fn events_are_read_however_the_stream_is_cut() {
        // teta-wot's two shapes, a keep-alive, a CRLF, a lone CR, and a BOM.
        let stream = "\u{feff}data: {\"x\":1}\n\n: keep-alive\r\n\r\ndata: 2\r\nevent: arrived\rid: t1\r\n\r\ndata:a\ndata:  b\n\nid\ndata\n\n";
        let want = [
            event("message", "{\"x\":1}", ""),
            event("arrived", "2", "t1"),
            event("message", "a\n b", "t1"),
            event("message", "", ""),
        ];
        for size in 1..=stream.len() {
            assert_eq!(cut(stream.as_bytes(), size), want, "in chunks of {size}");
        }
    }

    #[test]
    fn what_has_no_data_is_no_event_and_an_unended_one_is_dropped() {
        assert_eq!(cut(b"event: x\n\n:only a comment\n\n", 3), []);
        assert_eq!(cut(b"data: never ended\n", 4), []);
        // A CR at the very end ends its line, and the blank line after it.
        assert_eq!(cut(b"data: 1\r\r", 1), [event("message", "1", "")]);
        // An ID with a NUL is ignored; other fields are.
        assert_eq!(
            cut(b"id: a\0b\nretry: 5\nx: y\ndata: 1\n\n", 2),
            [event("message", "1", "")]
        );
    }

    #[test]
    fn a_character_split_across_chunks_is_kept_whole() {
        let stream = "data: \"µm\"\n\n".as_bytes();
        for size in 1..=stream.len() {
            assert_eq!(
                cut(stream, size),
                [event("message", "\"µm\"", "")],
                "{size}"
            );
        }
    }
}
