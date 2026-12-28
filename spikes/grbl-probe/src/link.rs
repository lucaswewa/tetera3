//! The TCP link to a grblHAL controller: lines and real-time bytes out, lines in, each
//! recorded with its time, and every line received parsed and kept.

use crate::parse::{self, Line, Report};
use crate::record::{Mark, Recorder};
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

/// What the reader thread passes on.
enum Got {
    Line(Duration, String),
    Closed(Duration, String),
}

/// A connection to a controller.
pub struct Link {
    /// Its letter in the session.
    pub name: char,
    /// How many axes its reports carry: 3 until `$I` says otherwise.
    pub axes: usize,
    /// Every line received and parsed, with when, in order.
    pub log: Vec<(Duration, Line)>,
    /// When the connection closed, and how, once it has.
    pub closed: Option<(Duration, String)>,
    out: Box<dyn Write + Send>,
    /// Over TCP, the socket, shut when the link is dropped: the reader's copy keeps it open.
    tcp: Option<TcpStream>,
    got: Receiver<Got>,
    rec: Arc<Recorder>,
}

impl Link {
    /// Connects to `addr`, trying again until `within` has passed, since a simulator just
    /// started takes a moment to listen. Each try is noted with how long it took: Windows
    /// itself tries a refused connection again, half a second later, within one try.
    pub fn connect(
        name: char,
        addr: SocketAddr,
        rec: &Arc<Recorder>,
        within: Duration,
    ) -> io::Result<Link> {
        let deadline = rec.now() + within;
        let (out, took) = loop {
            let tried = rec.now();
            let got = TcpStream::connect_timeout(&addr, Duration::from_secs(1));
            let took = (rec.now() - tried).as_millis();
            match got {
                Ok(stream) => break (stream, took),
                Err(e) if rec.now() < deadline => {
                    let text = format!("no connection to {addr} after {took} ms: {e}");
                    rec.note(name, &format!("{text}; trying again"));
                    thread::sleep(Duration::from_millis(20));
                }
                Err(e) => return Err(e),
            }
        };
        out.set_nodelay(true)?;
        rec.note(
            name,
            &format!("connected to {addr}, the try taking {took} ms"),
        );
        let mut link = Link::over(name, out.try_clone()?, out.try_clone()?, rec);
        link.tcp = Some(out);
        Ok(link)
    }

    /// A link over any stream of bytes: `input` from the controller, `out` to it. TCP for a
    /// simulator; pipes for the tests' fake.
    pub fn over(
        name: char,
        input: impl Read + Send + 'static,
        out: impl Write + Send + 'static,
        rec: &Arc<Recorder>,
    ) -> Link {
        let (tx, got) = mpsc::channel();
        let reader = rec.clone();
        thread::spawn(move || read(name, input, &reader, &tx));
        Link {
            name,
            axes: 3,
            log: Vec::new(),
            closed: None,
            out: Box::new(out),
            tcp: None,
            got,
            rec: rec.clone(),
        }
    }

    /// Records a note on this link.
    pub fn note(&self, text: &str) {
        self.rec.note(self.name, text);
    }

    /// The time now, on the session's clock.
    pub fn now(&self) -> Duration {
        self.rec.now()
    }

    /// Sends `text` as a line, and gives when.
    pub fn send(&mut self, text: &str) -> io::Result<Duration> {
        let at = self.rec.add(self.name, Mark::Sent, text.as_bytes());
        self.out.write_all(format!("{text}\n").as_bytes())?;
        Ok(at)
    }

    /// Sends one real-time byte, such as `?` or 0x85, and gives when.
    pub fn real_time(&mut self, byte: u8) -> io::Result<Duration> {
        let at = self.rec.add(self.name, Mark::RealTime, &[byte]);
        self.out.write_all(&[byte])?;
        Ok(at)
    }

    /// Takes in what comes until a line `stop` picks, which it gives, or until `deadline`
    /// on the session's clock, or until the connection closes: then None. A line the
    /// parsers refuse is noted in the session, with why.
    pub fn take_until(
        &mut self,
        deadline: Duration,
        mut stop: impl FnMut(&Line) -> bool,
    ) -> Option<Line> {
        while self.closed.is_none() {
            let left = deadline.checked_sub(self.rec.now())?;
            match self.got.recv_timeout(left) {
                Ok(Got::Line(at, text)) => match parse::line(&text, self.axes) {
                    Ok(line) => {
                        self.log.push((at, line.clone()));
                        if stop(&line) {
                            return Some(line);
                        }
                    }
                    Err(why) => self.note(&format!("refused: {why}")),
                },
                Ok(Got::Closed(at, why)) => self.closed = Some((at, why)),
                Err(mpsc::RecvTimeoutError::Timeout) => return None,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    self.closed = Some((self.rec.now(), "the reader ended".into()));
                }
            }
        }
        None
    }

    /// Sends `text` and gives the lines that come back up to its `ok` or `error:N`, which
    /// is last, within `within`.
    pub fn command(&mut self, text: &str, within: Duration) -> io::Result<Vec<Line>> {
        let from = self.log.len();
        let deadline = self.send(text)? + within;
        let end = self.take_until(deadline, |l| matches!(l, Line::Ok | Line::Error(_)));
        match end {
            Some(_) => Ok(self.log[from..].iter().map(|(_, l)| l.clone()).collect()),
            None => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("no answer to {text}"),
            )),
        }
    }

    /// Asks for a status report with `byte`, `?` or grblHAL's 0x87, and gives the first that
    /// comes within `within`. A report received before it asked answered an earlier request:
    /// it is kept in the log, but passed over.
    pub fn report_by(&mut self, byte: u8, within: Duration) -> io::Result<Option<Report>> {
        let asked = self.real_time(byte)?;
        let report = |l: &Line| matches!(l, Line::Report(_));
        while let Some(Line::Report(r)) = self.take_until(asked + within, report) {
            if self.log.last().is_some_and(|(at, _)| *at >= asked) {
                return Ok(Some(r));
            }
        }
        Ok(None)
    }

    /// Asks for a report every `pace` until one satisfies `done`, which it gives, or until
    /// `within` has passed: then None. Each report it sees goes to `seen`.
    pub fn until(
        &mut self,
        within: Duration,
        pace: Duration,
        seen: &mut Vec<(Duration, Report)>,
        mut done: impl FnMut(&Report) -> bool,
    ) -> io::Result<Option<Report>> {
        let deadline = self.now() + within;
        while self.now() < deadline && self.closed.is_none() {
            if let Some(r) = self.report_by(b'?', Duration::from_secs(1))? {
                seen.push((
                    self.log.last().map_or(Duration::ZERO, |(at, _)| *at),
                    r.clone(),
                ));
                if done(&r) {
                    return Ok(Some(r));
                }
            }
            thread::sleep(pace);
        }
        Ok(None)
    }

    /// The lines received since `from`, on the session's clock.
    pub fn since(&self, from: Duration) -> impl Iterator<Item = &Line> {
        self.log
            .iter()
            .filter(move |(at, _)| *at >= from)
            .map(|(_, l)| l)
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        if let Some(tcp) = &self.tcp {
            let _ = tcp.shutdown(Shutdown::Both);
        }
    }
}

/// Reads lines from `input` until it closes, recording each and passing it on.
fn read(name: char, mut input: impl Read, rec: &Recorder, tx: &Sender<Got>) {
    let (mut buf, mut line) = ([0u8; 4096], Vec::new());
    let why = loop {
        let n = match input.read(&mut buf) {
            Ok(0) => break "closed by the other end".to_string(),
            Ok(n) => n,
            Err(e) => break e.to_string(),
        };
        for &b in &buf[..n] {
            if b != b'\n' {
                line.push(b);
                continue;
            }
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            let at = rec.add(name, Mark::Received, &line);
            let text = String::from_utf8_lossy(&line).into_owned();
            if tx.send(Got::Line(at, text)).is_err() {
                return;
            }
            line.clear();
        }
    };
    if !line.is_empty() {
        let at = rec.add(name, Mark::Received, &line);
        let _ = tx.send(Got::Line(at, String::from_utf8_lossy(&line).into_owned()));
    }
    rec.note(name, &format!("connection closed: {why}"));
    let _ = tx.send(Got::Closed(rec.now(), why));
}
