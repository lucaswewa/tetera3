//! What a worker, or uv, writes to its standard error: each line into the server's log, read
//! leniently, as it may mix encodings (ADR-0030); and its last lines kept, for the error that
//! says why it failed.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};

/// The most lines a tail keeps.
const LINES: usize = 12;

/// The most bytes a tail keeps.
const BYTES: usize = 4096;

/// The longest line logged: a longer one is logged in parts.
const LONGEST: usize = 8192;

/// The last lines a process wrote: at most 12, and at most 4,096 bytes of them.
#[derive(Debug, Default)]
pub(crate) struct Tail {
    lines: VecDeque<String>,
    bytes: usize,
}

impl Tail {
    /// Keeps `line`, letting the oldest go past the limits.
    pub(crate) fn push(&mut self, line: &str) {
        let mut line = line.to_owned();
        if line.len() > BYTES {
            let mut cut = BYTES;
            while !line.is_char_boundary(cut) {
                cut -= 1;
            }
            line.truncate(cut);
        }
        self.bytes += line.len();
        self.lines.push_back(line);
        while self.lines.len() > LINES || self.bytes > BYTES {
            let gone = self.lines.pop_front().expect("a line past the limits");
            self.bytes -= gone.len();
        }
    }

    /// The lines kept, oldest first, each on a line of its own.
    pub(crate) fn text(&self) -> String {
        Vec::from_iter(self.lines.iter().map(String::as_str)).join("\n")
    }
}

/// A tail, shared between the thread that reads and whoever reports a failure.
pub(crate) type Shared = Arc<Mutex<Tail>>;

/// The tail's text now.
pub(crate) fn text(tail: &Shared) -> String {
    tail.lock().unwrap_or_else(PoisonError::into_inner).text()
}

/// Reads `from` on a thread of its own until it closes, logging each line as `who` wrote it
/// for the extension `id`, and keeping the last ones in `tail`.
pub(crate) fn follow(
    from: impl Read + Send + 'static,
    id: String,
    who: &'static str,
    tail: Shared,
) -> std::io::Result<JoinHandle<()>> {
    thread::Builder::new()
        .name(format!("tetera-python-{who}-log"))
        .spawn(move || {
            let mut reader = BufReader::new(from);
            let mut line = Vec::new();
            let emit = |line: &mut Vec<u8>| {
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                let text = String::from_utf8_lossy(line);
                tracing::info!(target: "tetera_ext_python", extension = %id, "{who}: {text}");
                tail.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(&text);
                line.clear();
            };
            loop {
                let available = match reader.fill_buf() {
                    Ok([]) | Err(_) => break,
                    Ok(available) => available,
                };
                let (taken, ended) = match available.iter().position(|&b| b == b'\n') {
                    Some(at) => (at + 1, true),
                    None => (available.len(), false),
                };
                let room = LONGEST - line.len();
                let taken = taken.min(room);
                line.extend_from_slice(&available[..taken]);
                reader.consume(taken);
                if ended && line.last() == Some(&b'\n') {
                    line.pop();
                    emit(&mut line);
                } else if line.len() == LONGEST {
                    emit(&mut line);
                }
            }
            if !line.is_empty() {
                emit(&mut line);
            }
        })
}
