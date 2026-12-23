//! What a server says: its standard output and error, each read by a thread of its own as it
//! comes, the last lines kept; and where it listens, from the line it prints once it serves.
//!
//! Each stream's lines are kept in the order it said them. The two streams' interleave as
//! their readers kept them, which needn't be the order the server wrote them in.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::net::SocketAddr;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use tetera_core::{Clock, MonoTime};

/// What the server prints on its standard output once it serves, before its address.
pub(crate) const LISTENING: &str = "tetera-server: listening on http://";

/// How many of its last lines are kept.
const KEPT: usize = 2000;

/// What has been said, and what has ended.
#[derive(Debug, Default)]
struct Said {
    lines: VecDeque<String>,
    listening: Option<SocketAddr>,
    /// How many of the two streams have ended.
    ended: usize,
}

/// How a wait for the listening line ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Listening {
    /// It listens there.
    At(SocketAddr),
    /// Both its streams ended first: it stopped.
    Ended,
    /// The deadline passed first.
    Late,
}

/// A server's output, as its readers keep it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Output {
    shared: Arc<(Mutex<Said>, Condvar)>,
}

impl Output {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Reads `stream`, named `name`, on a thread of its own until it ends: each line kept,
    /// and the listening line read for its address.
    pub(crate) fn read(&self, stream: impl Read + Send + 'static, name: &str) -> JoinHandle<()> {
        let output = self.clone();
        let reading = move || {
            let mut reader = BufReader::new(stream);
            let mut line = Vec::new();
            loop {
                line.clear();
                match reader.read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let text = String::from_utf8_lossy(&line);
                        output.said(text.trim_end_matches(['\r', '\n']));
                    }
                }
            }
            let (said, changed) = &*output.shared;
            lock(said).ended += 1;
            changed.notify_all();
        };
        let thread = std::thread::Builder::new().name(format!("tetera-testkit-{name}"));
        thread
            .spawn(reading)
            .expect("a thread to read the server's output")
    }

    /// Keeps `line`.
    fn said(&self, line: &str) {
        let (said, changed) = &*self.shared;
        let mut said = lock(said);
        if let Some(address) = line.strip_prefix(LISTENING) {
            said.listening = said.listening.or(address.trim().parse().ok());
        }
        if said.lines.len() == KEPT {
            said.lines.pop_front();
        }
        said.lines.push_back(line.to_owned());
        changed.notify_all();
    }

    /// Waits until the server says where it listens, its streams end, or `deadline` passes on
    /// `clock`.
    pub(crate) fn wait_listening(&self, clock: &dyn Clock, deadline: MonoTime) -> Listening {
        let found = self.wait(clock, deadline, |said| {
            (said.listening.map(Listening::At)).or((said.ended == 2).then_some(Listening::Ended))
        });
        found.unwrap_or(Listening::Late)
    }

    /// Waits until a line that holds `what` is said, or `deadline` passes on `clock`: the line.
    /// Lines said before count.
    pub(crate) fn wait_line(
        &self,
        clock: &dyn Clock,
        deadline: MonoTime,
        what: &str,
    ) -> Option<String> {
        let found = self.wait(clock, deadline, |said| {
            let line = said.lines.iter().find(|line| line.contains(what)).cloned();
            match line {
                Some(line) => Some(Some(line)),
                None if said.ended == 2 => Some(None),
                None => None,
            }
        });
        found.flatten()
    }

    /// Waits until `found` finds something, or `deadline` passes.
    fn wait<T>(
        &self,
        clock: &dyn Clock,
        deadline: MonoTime,
        found: impl Fn(&Said) -> Option<T>,
    ) -> Option<T> {
        let (said, changed) = &*self.shared;
        let mut said = lock(said);
        loop {
            if let Some(found) = found(&said) {
                return Some(found);
            }
            let now = clock.now();
            if now >= deadline {
                return None;
            }
            let left = deadline.saturating_since(now);
            said = match changed.wait_timeout(said, left) {
                Ok((said, _)) => said,
                Err(poisoned) => poisoned.into_inner().0,
            };
        }
    }

    /// The lines kept, one a line, as their readers kept them: each stream's in its order.
    pub(crate) fn text(&self) -> String {
        let said = lock(&self.shared.0);
        let lines: Vec<&str> = said.lines.iter().map(String::as_str).collect();
        lines.join("\n")
    }

    /// The last `n` lines kept.
    pub(crate) fn last(&self, n: usize) -> String {
        let said = lock(&self.shared.0);
        let skip = said.lines.len().saturating_sub(n);
        let lines: Vec<&str> = said.lines.iter().skip(skip).map(String::as_str).collect();
        lines.join("\n")
    }
}

fn lock(said: &Mutex<Said>) -> MutexGuard<'_, Said> {
    said.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tetera_core::{ManualClock, UtcTime};

    /// Reads `streams`, each a name and what it says, into one output: at once, as a server's
    /// are, or, `one_by_one`, each to its end before the next is read. The output, and the
    /// readers not yet joined.
    fn read_all(
        streams: [(&str, &'static [u8]); 2],
        one_by_one: bool,
    ) -> (Output, Vec<JoinHandle<()>>) {
        let output = Output::new();
        let mut readers = Vec::new();
        for (name, said) in streams {
            let reader = output.read(said, name);
            if one_by_one {
                reader.join().unwrap();
            } else {
                readers.push(reader);
            }
        }
        (output, readers)
    }

    #[test]
    fn the_listening_line_says_where_and_every_line_is_kept() {
        let listening = "tetera-server: listening on http://127.0.0.1:5003";
        let stdout = (
            "stdout",
            &b"tetera-server: listening on http://127.0.0.1:5003\r\n"[..],
        );
        let stderr = ("stderr", &b" INFO serving\nlast, unended"[..]);
        let clock = ManualClock::new(UtcTime::UNIX_EPOCH);
        let later = clock.now().saturating_add(Duration::from_secs(60));
        // Read at once, the two readers keep their lines in an order of their own. Read one
        // by one, each first in turn, they keep them in each order there is.
        let ways = [
            ([stdout, stderr], false),
            ([stdout, stderr], true),
            ([stderr, stdout], true),
        ];
        for (streams, one_by_one) in ways {
            let (output, readers) = read_all(streams, one_by_one);
            let heard = output.wait_listening(&clock, later);
            assert_eq!(heard, Listening::At("127.0.0.1:5003".parse().unwrap()));
            readers.into_iter().for_each(|r| r.join().unwrap());
            // Every line is kept whole, without its CR or LF, the last one, unended, too; and
            // a stream's lines in its order, however the two streams' interleave.
            let text = output.text();
            let lines: Vec<&str> = text.lines().collect();
            let mut kept = lines.clone();
            kept.sort_unstable();
            assert_eq!(
                kept,
                [" INFO serving", "last, unended", listening],
                "{text}"
            );
            let place = |line: &str| lines.iter().position(|kept| *kept == line);
            assert!(place(" INFO serving") < place("last, unended"), "{text}");
            let line = output.wait_line(&clock, clock.now(), "serving");
            assert_eq!(line.as_deref(), Some(" INFO serving"));
        }
    }

    #[test]
    fn a_server_that_ends_or_is_late_is_told_from_one_that_listens() {
        let output = Output::new();
        let clock = ManualClock::new(UtcTime::UNIX_EPOCH);
        // The deadline is now, and nothing has been said.
        assert_eq!(output.wait_listening(&clock, clock.now()), Listening::Late);
        let ends = [
            output.read(&b"no line\n"[..], "stdout"),
            output.read(&b""[..], "stderr"),
        ];
        let later = clock.now().saturating_add(Duration::from_secs(60));
        assert_eq!(output.wait_listening(&clock, later), Listening::Ended);
        assert_eq!(output.wait_line(&clock, later, "never"), None);
        ends.into_iter().for_each(|e| e.join().unwrap());
    }

    #[test]
    fn only_the_last_lines_are_kept() {
        let output = Output::new();
        for n in 0..KEPT + 5 {
            output.said(&n.to_string());
        }
        assert_eq!(output.text().lines().count(), KEPT);
        assert_eq!(output.text().lines().next(), Some("5"));
        // The last of them as they were said, here by one thread alone.
        assert_eq!(output.last(2), format!("{}\n{}", KEPT + 3, KEPT + 4));
        assert_eq!(output.last(KEPT + 1), output.text());
    }
}
