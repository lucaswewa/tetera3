//! The host's end of a worker's channel (ADR-0030, rules 5 to 10): each message its length,
//! a little-endian `u32`, then that many bytes of UTF-8 JSON, an object with an `id` and a
//! `type`. Either end may ask, each numbering its own questions from 1, and an answer, `done`
//! or `error`, has its question's ID.
//!
//! A thread of its own reads what the worker sends, so that the worker's end never fills
//! while the host writes, and so that a worker that ends is heard whatever the host is doing.
//! Once what comes isn't a message, or the worker closes its end, the channel is of no more
//! use: where the next message would begin can't be known.

use serde_json::{Map, Value};
use std::fmt;
use std::io::{self, Read, Write};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use tetera_core::{Error, ErrorKind};

/// The most bytes in a message: frames go through mappings, not messages.
pub(crate) const MAX_MESSAGE: usize = 16 << 20;

/// A message: its ID, its type, and its other fields.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Message {
    /// Its ID: its question's, for an answer.
    pub id: u64,
    /// Its type: `done` and `error` answer, anything else asks.
    pub kind: String,
    /// Its other fields.
    pub fields: Map<String, Value>,
}

impl Message {
    /// Its field `name`, if it is a text.
    pub(crate) fn text(&self, name: &str) -> Option<&str> {
        self.fields.get(name).and_then(Value::as_str)
    }
}

/// Why a channel is of no more use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Broken {
    /// The worker closed its end: it has ended, or is ending.
    Closed,
    /// What came isn't a message, or isn't one that can come now; or the worker said that
    /// what the host sent wasn't, as its last word.
    Protocol(String),
    /// It can't be read or written: Windows' words.
    Io(String),
}

impl fmt::Display for Broken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Closed => f.write_str("it closed the channel"),
            Self::Protocol(why) => write!(f, "the channel broke: {why}"),
            Self::Io(why) => write!(f, "the channel can't be used: {why}"),
        }
    }
}

/// How a question to the worker failed.
#[derive(Debug)]
pub(crate) enum Failed {
    /// The worker answered with an error, which it goes on after.
    Answer(Error),
    /// The question's message is longer than a message may be: nothing was sent.
    TooLong(usize),
    /// The channel broke, before or as it was asked: the worker is of no more use.
    Broken(Broken),
}

/// Why a message wasn't sent.
#[derive(Debug)]
enum Unsent {
    /// It is longer than a message may be, by its bytes.
    TooLong(usize),
    /// The channel is broken.
    Broken(Broken),
}

impl Unsent {
    /// As a question's failure.
    fn failed(self) -> Failed {
        match self {
            Self::TooLong(n) => Failed::TooLong(n),
            Self::Broken(broken) => Failed::Broken(broken),
        }
    }
}

/// What the host answers to a question the worker asks while the host waits for an answer of
/// its own: a value, or an error, which the worker raises.
pub(crate) type Theirs<'a> = dyn FnMut(&Message) -> Result<Value, Error> + 'a;

/// What was read from the worker's end: a message, or why nothing more will come.
type Heard = Result<Message, Broken>;

/// The host's end of a worker's channel.
pub(crate) struct Channel {
    /// The worker's standard input, until it is closed.
    writer: Option<Box<dyn Write + Send>>,
    /// What the thread that reads has heard.
    heard: Receiver<Heard>,
    /// The ID of the host's next question.
    next: u64,
    /// Why it broke, once it has.
    broken: Option<Broken>,
}

impl fmt::Debug for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        (f.debug_struct("Channel"))
            .field("open", &self.writer.is_some())
            .field("next", &self.next)
            .field("broken", &self.broken)
            .finish_non_exhaustive()
    }
}

impl Channel {
    /// The channel that reads `reader`, the worker's standard output, on a thread of its own,
    /// and writes `writer`, its standard input.
    pub(crate) fn new(
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
    ) -> io::Result<Self> {
        let (tell, heard) = mpsc::channel();
        thread::Builder::new()
            .name("tetera-python-channel".to_owned())
            .spawn(move || listen(reader, &tell))?;
        Ok(Self {
            writer: Some(Box::new(writer)),
            heard,
            next: 1,
            broken: None,
        })
    }

    /// Closes the host's end: a worker whose standard input closes ends, even in the middle
    /// of a run.
    pub(crate) fn close(&mut self) {
        self.writer = None;
    }

    /// The next message the worker sends, as it comes.
    pub(crate) fn hear(&mut self) -> Result<Message, Broken> {
        if let Some(broken) = &self.broken {
            return Err(broken.clone());
        }
        // The thread that reads ends after it says why, so its end can't go first.
        let heard = self.heard.recv().unwrap_or(Err(Broken::Closed));
        if let Err(broken) = &heard {
            self.broken = Some(broken.clone());
        }
        heard
    }

    /// Answers the worker's question `id`: `done` with the value, or `error` with the
    /// error's kind and words.
    pub(crate) fn answer(&mut self, id: u64, answer: Result<Value, Error>) -> Result<(), Broken> {
        let mut fields = Map::new();
        let kind = match answer {
            Ok(value) => {
                fields.insert("value".to_owned(), value);
                "done"
            }
            Err(e) => {
                fields.insert("kind".to_owned(), e.kind().name().into());
                fields.insert("message".to_owned(), e.to_string().into());
                "error"
            }
        };
        match self.send(id, kind, fields) {
            Ok(()) => Ok(()),
            Err(Unsent::Broken(broken)) => Err(broken),
            Err(Unsent::TooLong(n)) => self.answer(
                id,
                Err(Error::internal(format!(
                    "the host's answer of {n} bytes is longer than a message may be"
                ))),
            ),
        }
    }

    /// Asks the worker `kind`, with `fields`, and waits for its answer: its `done`'s value, or
    /// its `error`. A question the worker asks meanwhile is answered by `theirs`.
    pub(crate) fn ask(
        &mut self,
        kind: &str,
        fields: Map<String, Value>,
        theirs: &mut Theirs<'_>,
    ) -> Result<Value, Failed> {
        let id = self.next;
        self.next += 1;
        self.send(id, kind, fields).map_err(Unsent::failed)?;
        loop {
            let mut heard = self.hear().map_err(Failed::Broken)?;
            match heard.kind.as_str() {
                // The worker's last word: what the host sent wasn't a message it could take.
                "error" if heard.id == 0 => {
                    let why = heard.text("message").unwrap_or("it said nothing of why");
                    return Err(self.breaks(format!("the worker says: {why}")));
                }
                "done" if heard.id == id => {
                    return Ok(heard.fields.remove("value").unwrap_or(Value::Null));
                }
                "error" if heard.id == id => return Err(Failed::Answer(error_of(&heard))),
                "done" | "error" => {
                    return Err(self.breaks(format!(
                        "`{}` came under id {}, when question {id} was asked",
                        heard.kind, heard.id
                    )));
                }
                _ => {
                    let answer = theirs(&heard);
                    self.answer(heard.id, answer).map_err(Failed::Broken)?;
                }
            }
        }
    }

    /// Sends a message of `kind`, with its ID and `fields`, whole.
    fn send(&mut self, id: u64, kind: &str, fields: Map<String, Value>) -> Result<(), Unsent> {
        if let Some(broken) = &self.broken {
            return Err(Unsent::Broken(broken.clone()));
        }
        let mut message = Map::with_capacity(fields.len() + 2);
        message.insert("id".to_owned(), id.into());
        message.insert("type".to_owned(), kind.into());
        message.extend(fields);
        let text = serde_json::to_vec(&Value::Object(message))
            .map_err(|e| Unsent::Broken(Broken::Protocol(format!("a message unwritten: {e}"))))?;
        if text.len() > MAX_MESSAGE {
            return Err(Unsent::TooLong(text.len()));
        }
        let length = u32::try_from(text.len()).expect("a message's length fits 32 bits");
        let mut whole = Vec::with_capacity(4 + text.len());
        whole.extend_from_slice(&length.to_le_bytes());
        whole.extend_from_slice(&text);
        let Some(writer) = self.writer.as_mut() else {
            return Err(Unsent::Broken(Broken::Io("the host closed it".to_owned())));
        };
        if let Err(e) = writer.write_all(&whole).and_then(|()| writer.flush()) {
            let broken = Broken::Io(format!("the worker can't be written to: {e}"));
            self.broken = Some(broken.clone());
            return Err(Unsent::Broken(broken));
        }
        Ok(())
    }

    /// Breaks the channel for `why`.
    fn breaks(&mut self, why: String) -> Failed {
        let broken = Broken::Protocol(why);
        self.broken = Some(broken.clone());
        Failed::Broken(broken)
    }
}

/// The error an `error` answer says: its kind, its words, and where in the parameters, for
/// parameters that won't do.
fn error_of(answer: &Message) -> Error {
    let kind = (answer.fields.get("kind").cloned())
        .and_then(|kind| serde_json::from_value::<ErrorKind>(kind).ok())
        .unwrap_or(ErrorKind::Internal);
    let message = answer.text("message").unwrap_or("it said nothing of why");
    match answer.text("at") {
        Some(at) if kind == ErrorKind::InvalidArgument => {
            tetera_node_api::node::wrong_at(at, message)
        }
        _ => Error::new(kind, message),
    }
}

/// Reads messages from `reader` until it ends, telling each to `tell`; then why it ended.
fn listen(mut reader: impl Read, tell: &Sender<Heard>) {
    loop {
        let heard = read(&mut reader);
        let ended = heard.is_err();
        if tell.send(heard).is_err() || ended {
            return;
        }
    }
}

/// The next message in `reader`, or why there is none.
pub(crate) fn read(reader: &mut impl Read) -> Heard {
    let mut length = [0_u8; 4];
    take(reader, &mut length, true)?;
    let length = u32::from_le_bytes(length) as usize;
    if length > MAX_MESSAGE {
        return Err(Broken::Protocol(format!(
            "a message of {length} bytes is longer than {MAX_MESSAGE}"
        )));
    }
    let mut body = vec![0_u8; length];
    take(reader, &mut body, false)?;
    parse(&body)
}

/// Fills `into` from `reader`: a reader that ends before the first byte, when `at_start`, has
/// closed; one that ends after it has cut a message short.
fn take(reader: &mut impl Read, into: &mut [u8], at_start: bool) -> Result<(), Broken> {
    let mut filled = 0;
    while filled < into.len() {
        match reader.read(&mut into[filled..]) {
            Ok(0) if at_start && filled == 0 => return Err(Broken::Closed),
            Ok(0) => return Err(Broken::Protocol("a message cut short".to_owned())),
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            // A pipe whose other end has closed, as Windows says it.
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe && at_start && filled == 0 => {
                return Err(Broken::Closed);
            }
            Err(e) => return Err(Broken::Io(format!("the worker can't be read from: {e}"))),
        }
    }
    Ok(())
}

/// A message's body as a message: UTF-8 JSON, an object with a whole `id`, 0 or more, and a
/// textual `type`.
pub(crate) fn parse(body: &[u8]) -> Heard {
    let value: Value = serde_json::from_slice(body)
        .map_err(|e| Broken::Protocol(format!("what came isn't UTF-8 JSON: {e}")))?;
    let not =
        || Broken::Protocol("what came isn't a message: an object with an id and a type".into());
    let Value::Object(mut fields) = value else {
        return Err(not());
    };
    let id = fields
        .remove("id")
        .and_then(|id| id.as_u64())
        .ok_or_else(not)?;
    let kind = match fields.remove("type") {
        Some(Value::String(kind)) => kind,
        _ => return Err(not()),
    };
    Ok(Message { id, kind, fields })
}
