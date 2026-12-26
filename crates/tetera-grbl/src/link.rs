//! The link to a controller: a serial port by its name, or TCP, as grblHAL's simulator and
//! its network builds serve it, or any [`Port`] a test gives; a reader thread that hands on
//! each line with its time; and every exchange recorded on a [`Recorder`].
//!
//! Ported from P0.06's spike, `spikes/grbl-probe/src/link.rs`, which spoke TCP alone and
//! kept the lines for the one thread that drove it. Here the reader hands each line to the
//! [`Controller`](crate::Controller), which any thread may use, and the serial port is new.

use crate::record::{Mark, Recorder};
use crate::watch::lock;
use std::fmt;
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use tetera_core::{Error, MonoTime, Result};

/// A connection to a controller, as a [`Link`] drives it: its reader thread reads, and any
/// thread writes.
pub trait Port: Send + Sync {
    /// Reads what has come into `buf`: it blocks until something has, gives 0 once the port
    /// is closed at either end, and an error once it has failed.
    fn read(&self, buf: &mut [u8]) -> io::Result<usize>;

    /// Writes all of `bytes`.
    fn write(&self, bytes: &[u8]) -> io::Result<()>;

    /// Closes it: a read waiting on it returns, and so does every read after.
    fn close(&self);

    /// What it is, for messages: `COM3`, `127.0.0.1:5006`.
    fn name(&self) -> String;
}

/// How long a serial or TCP read waits before it looks whether its port was closed.
const LOOK: Duration = Duration::from_millis(100);
/// How long a write may block, as a controller that reads nothing leaves it: then it fails,
/// and the link is lost.
const WRITE: Duration = Duration::from_secs(5);

/// Where a controller is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Address {
    /// A serial port, by its name, such as `COM3`, at a baud rate. grblHAL's USB serial
    /// ignores the rate; a UART takes 115,200.
    Serial {
        /// The port's name.
        name: String,
        /// Its baud rate.
        baud: u32,
    },
    /// A TCP port on a host: grblHAL's simulator, started with `-p <port>`, or a network
    /// build.
    Tcp {
        /// The host's name or address.
        host: String,
        /// The port.
        port: u16,
    },
}

impl Address {
    /// The baud rate grblHAL's UARTs take.
    pub const BAUD: u32 = 115_200;

    /// Opens a port to it. A TCP connection is tried for `within` at most.
    pub fn open(&self, within: Duration) -> Result<Arc<dyn Port>> {
        Ok(match self {
            Address::Serial { name, baud } => Arc::new(SerialPort::open(name, *baud)?),
            Address::Tcp { host, port } => Arc::new(TcpPort::connect(host, *port, within)?),
        })
    }
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Address::Serial { name, baud } => write!(f, "{name} at {baud} baud"),
            Address::Tcp { host, port } => write!(f, "{host}:{port}"),
        }
    }
}

/// A serial port, through the crate `serial2`: 8 data bits, no parity, one stop bit, no flow
/// control, and DTR set, as terminals set it, so a USB serial device that waits for it
/// talks. It reads in turns of 100 ms, looking between them whether it was closed.
pub struct SerialPort {
    port: serial2::SerialPort,
    name: String,
    closed: AtomicBool,
}

impl SerialPort {
    /// Opens the serial port `name`, such as `COM3`, at `baud`. A port that isn't there is
    /// [`NotFound`](tetera_core::ErrorKind::NotFound), naming the ports there are; one another
    /// program holds is [`Busy`](tetera_core::ErrorKind::Busy).
    pub fn open(name: &str, baud: u32) -> Result<SerialPort> {
        let settings = |mut s: serial2::Settings| {
            s.set_raw();
            s.set_baud_rate(baud)?;
            Ok(s)
        };
        let opened = serial2::SerialPort::open(name, settings).and_then(|mut port| {
            port.set_read_timeout(LOOK)?;
            port.set_write_timeout(WRITE)?;
            // A port without the line, such as a virtual one, still opens.
            let _ = port.set_dtr(true);
            Ok(port)
        });
        let port = opened.map_err(|e| {
            let ports = serial2::SerialPort::available_ports().unwrap_or_default();
            let ports: Vec<String> = ports.iter().map(|p| p.display().to_string()).collect();
            open_error(name, e, &ports)
        })?;
        Ok(SerialPort {
            port,
            name: name.into(),
            closed: AtomicBool::new(false),
        })
    }
}

/// Why the serial port `name` didn't open, with the ports there are, `available`.
fn open_error(name: &str, e: io::Error, available: &[String]) -> Error {
    let there = if available.is_empty() {
        "there is no serial port".to_string()
    } else {
        format!("the serial ports are {}", available.join(", "))
    };
    let error = match e.kind() {
        io::ErrorKind::NotFound => Error::not_found(format!("{name} isn't there: {there}")),
        io::ErrorKind::PermissionDenied => {
            Error::busy(format!("{name} is open in another program"))
        }
        _ => Error::hardware(format!("{name} didn't open: {e}")),
    };
    error.with_source(e)
}

impl Port for SerialPort {
    fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.closed.load(Ordering::SeqCst) {
                return Ok(0);
            }
            match self.port.read(buf) {
                Err(e) if e.kind() == io::ErrorKind::TimedOut => continue,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                other => return other,
            }
        }
    }

    fn write(&self, bytes: &[u8]) -> io::Result<()> {
        self.port.write_all(bytes)
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

/// A TCP connection, with Nagle's delay off, so a real-time byte goes at once. Its reads
/// wait in turns of 100 ms, looking between them whether it was closed.
pub struct TcpPort {
    stream: TcpStream,
    name: String,
    closed: AtomicBool,
}

impl fmt::Debug for SerialPort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SerialPort")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for TcpPort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TcpPort")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl TcpPort {
    /// Connects to `port` on `host`, trying each of its addresses for `within`.
    pub fn connect(host: &str, port: u16, within: Duration) -> Result<TcpPort> {
        let name = format!("{host}:{port}");
        let addresses = (host, port).to_socket_addrs().map_err(|e| {
            Error::not_found(format!("{name} isn't an address: {e}")).with_source(e)
        })?;
        let mut last = None;
        for address in addresses {
            match TcpStream::connect_timeout(&address, within) {
                Ok(stream) => return TcpPort::over(stream, name),
                Err(e) => last = Some(e),
            }
        }
        let why = last.map_or("it has no address".to_string(), |e| e.to_string());
        Err(Error::hardware(format!(
            "couldn't connect to {name}: {why}"
        )))
    }

    /// A port over a connection already made, named `name`.
    pub fn over(stream: TcpStream, name: String) -> Result<TcpPort> {
        let set = stream
            .set_nodelay(true)
            .and_then(|()| stream.set_read_timeout(Some(LOOK)))
            .and_then(|()| stream.set_write_timeout(Some(WRITE)));
        set.map_err(|e| Error::hardware(format!("couldn't set up {name}: {e}")).with_source(e))?;
        Ok(TcpPort {
            stream,
            name,
            closed: AtomicBool::new(false),
        })
    }
}

impl Port for TcpPort {
    fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.closed.load(Ordering::SeqCst) {
                return Ok(0);
            }
            match (&self.stream).read(buf) {
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    continue;
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                // Shut down from this side, as `close` does, Windows may fail the read.
                Err(_) if self.closed.load(Ordering::SeqCst) => return Ok(0),
                other => return other,
            }
        }
    }

    fn write(&self, bytes: &[u8]) -> io::Result<()> {
        (&self.stream).write_all(bytes)
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let _ = self.stream.shutdown(Shutdown::Both);
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

/// The link lost: when, on the link's clock, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lost {
    /// When it was found lost.
    pub at: MonoTime,
    /// Why: the port closed or failed, or this side closed it, saying why.
    pub why: String,
}

/// What the reader thread hands on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Got {
    /// A line received, without its line ending, and when its end came.
    Line {
        /// When, on the link's clock.
        at: MonoTime,
        /// The line, read as UTF-8, any byte that isn't replaced.
        text: String,
    },
    /// The link is lost, and the reader has ended: nothing comes after it.
    Lost(Lost),
}

/// The longest line the reader keeps whole: past it, what came is handed on as a line, and
/// a new one begins. grblHAL's lines are far shorter.
const LONGEST: usize = 4096;

/// A link to a controller over a [`Port`]: lines and real-time bytes out, lines in, each
/// recorded with its time, as link `letter` of its session.
pub struct Link {
    shared: Arc<Shared>,
    reader: Mutex<Option<JoinHandle<()>>>,
}

struct Shared {
    port: Arc<dyn Port>,
    recorder: Arc<Recorder>,
    letter: char,
    name: String,
    /// Held while writing, so lines and bytes go out whole, in the order they are recorded.
    writing: Mutex<()>,
    state: Mutex<LinkState>,
}

#[derive(Default)]
struct LinkState {
    lost: Option<Lost>,
    /// Why this side closed it, or why a write failed, once one has.
    closing: Option<String>,
}

impl fmt::Debug for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Link")
            .field("name", &self.shared.name)
            .field("letter", &self.shared.letter)
            .finish_non_exhaustive()
    }
}

impl Link {
    /// Starts a link over `port`, recorded on `recorder` as link `letter`. Its reader thread
    /// hands each line received to `on`, with its time, until the link is lost, which it
    /// hands on last.
    pub fn start(
        port: Arc<dyn Port>,
        recorder: Arc<Recorder>,
        letter: char,
        on: impl FnMut(Got) + Send + 'static,
    ) -> Result<Link> {
        let name = port.name();
        recorder.note(letter, &format!("connected to {name}"));
        let shared = Arc::new(Shared {
            port,
            recorder,
            letter,
            name,
            writing: Mutex::new(()),
            state: Mutex::new(LinkState::default()),
        });
        let reading = shared.clone();
        let reader = std::thread::Builder::new()
            .name(format!("grbl reader {}", shared.name))
            .spawn(move || read(&reading, on))
            .map_err(|e| Error::internal(format!("couldn't start the link's reader: {e}")))?;
        Ok(Link {
            shared,
            reader: Mutex::new(Some(reader)),
        })
    }

    /// The port's name: `COM3`, `127.0.0.1:5006`.
    pub fn name(&self) -> &str {
        &self.shared.name
    }

    /// Its letter in the session.
    pub fn letter(&self) -> char {
        self.shared.letter
    }

    /// The session it records on.
    pub fn recorder(&self) -> &Arc<Recorder> {
        &self.shared.recorder
    }

    /// Records a note on this link.
    pub fn note(&self, text: &str) -> MonoTime {
        self.shared.recorder.note(self.shared.letter, text)
    }

    /// When it was lost, and why, once it has been.
    pub fn lost(&self) -> Option<Lost> {
        lock(&self.shared.state).lost.clone()
    }

    /// Sends `text` as a line, with its newline, and gives when. A line may hold printable
    /// ASCII alone, and none of grbl's real-time characters, `?`, `!` and `~`, which the
    /// controller would take out of it.
    pub fn send_line(&self, text: &str) -> Result<MonoTime> {
        check_line(text)?;
        let mut bytes = Vec::with_capacity(text.len() + 1);
        bytes.extend_from_slice(text.as_bytes());
        bytes.push(b'\n');
        self.send(Mark::Sent, text.as_bytes(), &bytes)
    }

    /// Sends one real-time byte, such as `?` or 0x85, and gives when.
    pub fn send_byte(&self, byte: u8) -> Result<MonoTime> {
        self.send(Mark::RealTime, &[byte], &[byte])
    }

    fn send(&self, mark: Mark, shown: &[u8], bytes: &[u8]) -> Result<MonoTime> {
        let shared = &self.shared;
        let _one = lock(&shared.writing);
        if let Some(lost) = self.lost() {
            return Err(lost_error(&shared.name, &lost));
        }
        let at = shared.recorder.add(shared.letter, mark, shown);
        if let Err(e) = shared.port.write(bytes) {
            let why = if gone(&e) {
                GONE.to_string()
            } else {
                format!("a write failed: {e}")
            };
            self.close(&why);
            return Err(Error::hardware(format!("{}: {why}", shared.name)).with_source(e));
        }
        Ok(at)
    }

    /// Closes it, saying `why`: the reader hands on the link as lost, for that reason, and
    /// ends. Nothing, if it is closed already.
    pub fn close(&self, why: &str) {
        let first = {
            let mut state = lock(&self.shared.state);
            let first = state.closing.is_none() && state.lost.is_none();
            if first {
                state.closing = Some(why.into());
            }
            first
        };
        if first {
            self.shared.port.close();
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.close("closed");
        let reader = lock(&self.reader).take();
        if let Some(reader) = reader
            && reader.thread().id() != std::thread::current().id()
        {
            let _ = reader.join();
        }
    }
}

/// Why a link is lost when the other end has gone, whichever of a read and a write finds it.
const GONE: &str = "closed by the other end";

/// Whether an error says the other end has gone.
fn gone(e: &io::Error) -> bool {
    use io::ErrorKind as K;
    let kinds = [
        K::BrokenPipe,
        K::ConnectionReset,
        K::ConnectionAborted,
        K::NotConnected,
        K::UnexpectedEof,
    ];
    kinds.contains(&e.kind())
}

/// The link's loss as an error.
pub(crate) fn lost_error(name: &str, lost: &Lost) -> Error {
    Error::hardware(format!("the link to {name} is lost: {}", lost.why))
}

/// Refuses a line that isn't printable ASCII, or holds a real-time character.
pub(crate) fn check_line(text: &str) -> Result<()> {
    let bad = text
        .bytes()
        .find(|&b| !(0x20..=0x7e).contains(&b) || matches!(b, b'?' | b'!' | b'~'));
    match bad {
        None => Ok(()),
        Some(b) => Err(Error::invalid_argument(format!(
            "a line to the controller can't hold {}: '{}'",
            crate::record::escape(&[b]),
            crate::record::escape(text.as_bytes())
        ))),
    }
}

/// Reads lines from the port until it closes or fails, recording each and handing it on.
fn read(shared: &Shared, mut on: impl FnMut(Got)) {
    let (mut buf, mut line) = ([0u8; 4096], Vec::new());
    let mut hand_on = |line: &mut Vec<u8>| {
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        let at = shared.recorder.add(shared.letter, Mark::Received, line);
        let text = String::from_utf8_lossy(line).into_owned();
        line.clear();
        on(Got::Line { at, text });
    };
    let why = loop {
        let n = match shared.port.read(&mut buf) {
            Ok(0) => break GONE.to_string(),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if gone(&e) => break GONE.to_string(),
            Err(e) => break e.to_string(),
        };
        for &b in &buf[..n] {
            if b == b'\n' || line.len() == LONGEST {
                hand_on(&mut line);
            }
            if b != b'\n' {
                line.push(b);
            }
        }
    };
    if !line.is_empty() {
        hand_on(&mut line);
    }
    // Lost from the far end, it is closed from this one too: a TCP connection shut at the
    // far end is otherwise held half open, until the link is dropped.
    shared.port.close();
    let lost = {
        let mut state = lock(&shared.state);
        let why = state.closing.clone().unwrap_or(why);
        let at = shared
            .recorder
            .note(shared.letter, &format!("connection closed: {why}"));
        let lost = Lost { at, why };
        state.lost = Some(lost.clone());
        lost
    };
    on(Got::Lost(lost));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_holds_printable_ascii_and_no_real_time_character() {
        for fine in [
            "",
            "$J=G53 G21 X1.000 F600",
            "G53 G1 X-1 Y2 Z3 F250",
            "(a note)",
        ] {
            assert!(check_line(fine).is_ok(), "{fine}");
        }
        for bad in ["G0 X1\n", "$X\r", "G4 P0?", "!", "~", "M117 é", "\t$$"] {
            let err = check_line(bad).unwrap_err();
            assert_eq!(err.kind(), tetera_core::ErrorKind::InvalidArgument, "{bad}");
        }
        assert_eq!(
            check_line("G4 P0?").unwrap_err().to_string(),
            "a line to the controller can't hold ?: 'G4 P0?'"
        );
    }

    #[test]
    fn a_serial_port_that_wont_open_says_why_and_names_the_ports_there_are() {
        let missing = io::Error::from(io::ErrorKind::NotFound);
        let ports = ["COM3".to_string(), "COM4".to_string()];
        let err = open_error("COM7", missing, &ports);
        assert_eq!(err.kind(), tetera_core::ErrorKind::NotFound);
        assert_eq!(
            err.to_string(),
            "COM7 isn't there: the serial ports are COM3, COM4"
        );
        let none = open_error("COM7", io::Error::from(io::ErrorKind::NotFound), &[]);
        assert_eq!(
            none.to_string(),
            "COM7 isn't there: there is no serial port"
        );
        let held = open_error(
            "COM3",
            io::Error::from(io::ErrorKind::PermissionDenied),
            &ports,
        );
        assert_eq!(
            (held.kind(), held.to_string()),
            (
                tetera_core::ErrorKind::Busy,
                "COM3 is open in another program".to_string()
            )
        );
        let other = open_error("COM3", io::Error::other("the device misbehaved"), &ports);
        assert_eq!(
            (other.kind(), other.to_string()),
            (
                tetera_core::ErrorKind::Hardware,
                "COM3 didn't open: the device misbehaved".to_string()
            )
        );
    }

    /// A port for the tests: a read waits until it is closed or told how to end, and a write
    /// fails as it is told to.
    #[derive(Default)]
    struct Test {
        state: std::sync::Mutex<TestState>,
        changed: std::sync::Condvar,
    }

    #[derive(Default)]
    struct TestState {
        closes: u32,
        read_ends: Option<io::ErrorKind>,
        read_gives_nothing: bool,
        write_fails: Option<io::ErrorKind>,
    }

    impl Test {
        fn set(&self, f: impl FnOnce(&mut TestState)) {
            f(&mut lock(&self.state));
            self.changed.notify_all();
        }
    }

    impl Port for Test {
        fn read(&self, _: &mut [u8]) -> io::Result<usize> {
            let mut s = lock(&self.state);
            loop {
                if s.closes > 0 || s.read_gives_nothing {
                    return Ok(0);
                }
                if let Some(kind) = s.read_ends {
                    return Err(io::Error::from(kind));
                }
                s = self.changed.wait(s).unwrap_or_else(|e| e.into_inner());
            }
        }

        fn write(&self, _: &[u8]) -> io::Result<()> {
            match lock(&self.state).write_fails {
                Some(kind) => Err(io::Error::from(kind)),
                None => Ok(()),
            }
        }

        fn close(&self) {
            self.set(|s| s.closes += 1);
        }

        fn name(&self) -> String {
            "a test's port".into()
        }
    }

    /// A link on a test's port, and what its reader hands on.
    fn link(port: &Arc<Test>) -> (Link, std::sync::mpsc::Receiver<Got>) {
        let clock: Arc<dyn tetera_core::Clock> = Arc::new(tetera_core::ManualClock::default());
        let (tx, rx) = std::sync::mpsc::channel();
        let link = Link::start(port.clone(), Recorder::new(clock), 'a', move |got| {
            let _ = tx.send(got);
        })
        .expect("started");
        (link, rx)
    }

    /// What the reader hands on last: the loss.
    fn lost(rx: &std::sync::mpsc::Receiver<Got>) -> Lost {
        let net = Duration::from_secs(120);
        match rx.recv_timeout(net).expect("the reader hands on the loss") {
            Got::Lost(lost) => lost,
            Got::Line { text, .. } => panic!("a line, '{text}', where the loss was due"),
        }
    }

    #[test]
    fn a_port_closed_or_reset_at_the_far_end_is_lost_and_closed_at_this_one() {
        for (end, why) in [
            (None, "closed by the other end"),
            (
                Some(io::ErrorKind::ConnectionReset),
                "closed by the other end",
            ),
            (Some(io::ErrorKind::BrokenPipe), "closed by the other end"),
            (Some(io::ErrorKind::PermissionDenied), "permission denied"),
        ] {
            let port = Arc::new(Test::default());
            let (link, rx) = link(&port);
            port.set(|s| match end {
                None => s.read_gives_nothing = true,
                Some(kind) => s.read_ends = Some(kind),
            });
            assert_eq!(lost(&rx).why, why, "{end:?}");
            assert_eq!(
                lock(&port.state).closes,
                1,
                "closed once it was lost: {end:?}"
            );
            assert_eq!(link.lost().map(|l| l.why).as_deref(), Some(why));
        }
    }

    #[test]
    fn a_write_that_finds_the_far_end_gone_loses_the_link_as_closed_by_it() {
        let port = Arc::new(Test::default());
        let (link, rx) = link(&port);
        port.set(|s| s.write_fails = Some(io::ErrorKind::BrokenPipe));
        let err = link.send_line("$G").unwrap_err();
        assert_eq!(err.kind(), tetera_core::ErrorKind::Hardware);
        assert_eq!(lost(&rx).why, "closed by the other end");
        let again = link.send_byte(b'?').unwrap_err();
        assert_eq!(
            again.to_string(),
            "the link to a test's port is lost: closed by the other end"
        );
    }

    #[test]
    fn an_address_says_where_it_is() {
        let serial = Address::Serial {
            name: "COM3".into(),
            baud: Address::BAUD,
        };
        assert_eq!(serial.to_string(), "COM3 at 115200 baud");
        let tcp = Address::Tcp {
            host: "127.0.0.1".into(),
            port: 5006,
        };
        assert_eq!(tcp.to_string(), "127.0.0.1:5006");
    }
}
