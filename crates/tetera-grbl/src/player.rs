//! A session played back as a controller, for P2.20 and the tests: a [`Port`] that expects
//! what one link of a session sent, in order, and gives back what it received.
//!
//! The play is strict. Each line and real-time byte written must be the next the session
//! sent; what the session received after a send is given back once that send is matched,
//! at once or after the time it took then, on the player's clock. A send that comes before
//! the answers to the one before it gives those answers back at once, as a controller would
//! have them queued. A write that isn't the next send is a mismatch: the write fails, saying
//! which it was, so the link is lost saying so, and the player gives back nothing more.

use crate::link::Port;
use crate::record::{Entry, Mark, Session, escape};
use crate::watch::{self, Look, Wakes, lock};
use std::collections::VecDeque;
use std::fmt;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tetera_core::{Cancel, Clock, MonoTime};

/// When the player gives back what the session received.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Timing {
    /// As soon as the send before it is matched.
    AtOnce,
    /// As long after the send before it was matched as it came after that send in the
    /// session, on the player's clock.
    AsRecorded,
}

/// One link of a session, played back as a controller.
pub struct Player {
    clock: Arc<dyn Clock>,
    timing: Timing,
    name: String,
    play: Mutex<Play>,
    wakes: Wakes,
}

struct Play {
    entries: Vec<Entry>,
    /// The next entry to play.
    next: usize,
    /// What has been given back and not yet read.
    out: VecDeque<u8>,
    /// When the last send was matched, on the clock, and when it was sent in the session.
    anchor: (MonoTime, Duration),
    mismatch: Option<String>,
    closed: bool,
    /// The received entries given back.
    released: u64,
}

impl fmt::Debug for Player {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Player")
            .field("name", &self.name)
            .field("timing", &self.timing)
            .finish_non_exhaustive()
    }
}

impl Player {
    /// Plays back link `link` of `session`, its notes left out, on `clock`.
    pub fn new(
        session: &Session,
        link: char,
        clock: Arc<dyn Clock>,
        timing: Timing,
    ) -> Arc<Player> {
        let entries = session
            .entries
            .iter()
            .filter(|e| e.link == link && e.mark != Mark::Note)
            .cloned()
            .collect();
        let anchor = (clock.now(), Duration::ZERO);
        Arc::new(Player {
            clock,
            timing,
            name: format!("a session's link {link}"),
            play: Mutex::new(Play {
                entries,
                next: 0,
                out: VecDeque::new(),
                anchor,
                mismatch: None,
                closed: false,
                released: 0,
            }),
            wakes: Wakes::default(),
        })
    }

    /// Whether every entry has been played, and read.
    pub fn finished(&self) -> bool {
        let play = lock(&self.play);
        play.next == play.entries.len() && play.out.is_empty()
    }

    /// How many entries have been played, of how many.
    pub fn played(&self) -> (usize, usize) {
        let play = lock(&self.play);
        (play.next, play.entries.len())
    }

    /// How many received lines it has given back.
    pub fn released(&self) -> u64 {
        lock(&self.play).released
    }

    /// Whether a received line is due that its reader hasn't given back yet: a test lets it
    /// settle before it moves the clock again.
    pub fn due(&self) -> bool {
        let play = lock(&self.play);
        if play.closed || play.mismatch.is_some() {
            return false;
        }
        let Some(entry) = play.entries.get(play.next) else {
            return false;
        };
        entry.mark == Mark::Received && play.due(entry, self.timing, self.clock.now())
    }

    /// The first write that wasn't the next send, and what was expected, if one came.
    pub fn mismatch(&self) -> Option<String> {
        lock(&self.play).mismatch.clone()
    }
}

/// An entry's bytes as they go over the wire: a line with its line ending.
fn wire(entry: &Entry) -> Vec<u8> {
    let mut bytes = entry.bytes().unwrap_or_default();
    match entry.mark {
        Mark::Sent => bytes.push(b'\n'),
        Mark::Received => bytes.extend_from_slice(b"\r\n"),
        Mark::RealTime | Mark::Note => {}
    }
    bytes
}

/// How an entry reads in a mismatch: `> $I`, `* \x85`.
fn shown(entry: &Entry) -> String {
    format!("{} {}", entry.mark.char(), entry.text)
}

impl Play {
    /// When `entry`, received, is due to be given back.
    fn due_at(&self, entry: &Entry, timing: Timing, now: MonoTime) -> MonoTime {
        match timing {
            Timing::AtOnce => now,
            Timing::AsRecorded => {
                let (matched, sent) = self.anchor;
                matched.saturating_add(entry.at.saturating_sub(sent))
            }
        }
    }

    fn due(&self, entry: &Entry, timing: Timing, now: MonoTime) -> bool {
        self.due_at(entry, timing, now) <= now
    }

    /// Gives back the next entry, received.
    fn release(&mut self) {
        if let Some(entry) = self.entries.get(self.next) {
            let bytes = wire(entry);
            self.out.extend(bytes);
            self.next += 1;
            self.released += 1;
        }
    }

    /// Gives back the received entries before the next send.
    fn release_all(&mut self) {
        while self
            .entries
            .get(self.next)
            .is_some_and(|e| e.mark == Mark::Received)
        {
            self.release();
        }
    }

    /// Matches `bytes`, written, against the sends to come.
    fn written(&mut self, mut bytes: &[u8], now: MonoTime) -> Result<(), String> {
        while !bytes.is_empty() {
            self.release_all();
            let Some(entry) = self.entries.get(self.next) else {
                return Err(format!(
                    "the session has ended, and '{}' was written",
                    escape(bytes)
                ));
            };
            let expected = wire(entry);
            let Some(rest) = bytes.strip_prefix(expected.as_slice()) else {
                return Err(format!(
                    "entry {} of the link was '{}', and '{}' was written",
                    self.next + 1,
                    shown(entry),
                    escape(bytes)
                ));
            };
            self.anchor = (now, entry.at);
            self.next += 1;
            bytes = rest;
        }
        Ok(())
    }
}

impl Port for Player {
    fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        let never = Cancel::new();
        let got = watch::wait(self.clock.as_ref(), &self.wakes, &never, |now| {
            let mut play = lock(&self.play);
            loop {
                if play.closed {
                    return Look::Done(Ok(0));
                }
                if play.mismatch.is_some() {
                    // The write that failed loses the link; until it is closed, nothing.
                    return Look::Until(MonoTime::MAX);
                }
                if !play.out.is_empty() {
                    let n = buf.len().min(play.out.len());
                    for (b, byte) in buf.iter_mut().zip(play.out.drain(..n)) {
                        *b = byte;
                    }
                    return Look::Done(Ok(n));
                }
                let Some(entry) = play.entries.get(play.next) else {
                    return Look::Until(MonoTime::MAX);
                };
                if entry.mark != Mark::Received {
                    return Look::Until(MonoTime::MAX);
                }
                let due = play.due_at(entry, self.timing, now);
                if now < due {
                    return Look::Until(due);
                }
                play.release();
            }
        });
        got.unwrap_or(Ok(0))
    }

    /// A write that isn't the next send fails, saying which it was, and so does every write
    /// after it.
    fn write(&self, bytes: &[u8]) -> io::Result<()> {
        let written = {
            let mut play = lock(&self.play);
            if play.closed {
                return Err(io::Error::from(io::ErrorKind::BrokenPipe));
            }
            if let Some(m) = &play.mismatch {
                return Err(io::Error::other(m.clone()));
            }
            let now = self.clock.now();
            let written = play.written(bytes, now);
            if let Err(m) = &written {
                play.mismatch = Some(m.clone());
            }
            written
        };
        self.wakes.wake();
        written.map_err(io::Error::other)
    }

    fn close(&self) {
        lock(&self.play).closed = true;
        self.wakes.wake();
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}
