//! A fake controller, for the tests: over pipes, it answers what the tests send as grblHAL's
//! documentation and its simulator say the controller would. It is no simulator: it moves at
//! once, and each `$H` either ends at once or homes until a soft reset, as the test asks.
//! While it homes, it answers `?` only with `$10`'s bit 12 set, as the simulator does, and
//! then Z rises 0.5 mm with each report.

use crate::link::Link;
use crate::record::Recorder;
use std::io::{self, BufReader, PipeReader, PipeWriter, Read, Write};
use std::sync::Arc;
use std::thread;

/// The welcome, as grblHAL gives it at compatibility level 0.
const WELCOME: &str = "GrblHAL 1.1f ['$' or '$HELP' for help]";

/// Starts a fake on a thread of its own, and gives the link to it. The `$H`s it is sent end
/// at once, or home until 0x18, as `ends` says for each in turn; past its end, they end.
pub fn start(rec: &Arc<Recorder>, ends: &[bool]) -> io::Result<Link> {
    let (from_probe, to_fake) = io::pipe()?;
    let (from_fake, to_probe) = io::pipe()?;
    let mut fake = Fake {
        state: "Idle",
        x: 0.0,
        z: 0.0,
        homing_reports: false,
        ends: ends.iter().copied().rev().collect(),
        out: to_probe,
    };
    thread::spawn(move || fake.serve(from_probe));
    Ok(Link::over('a', from_fake, to_fake, rec))
}

struct Fake {
    state: &'static str,
    x: f64,
    z: f64,
    /// Whether `$10`'s bit 12, "Enable when homing", is set: reports while it homes.
    homing_reports: bool,
    /// Whether each `$H` to come ends at once, the next last.
    ends: Vec<bool>,
    out: PipeWriter,
}

impl Fake {
    /// Answers each real-time byte as it comes, and each line once it ends, until the probe
    /// closes its end.
    fn serve(&mut self, input: PipeReader) {
        let mut line = Vec::new();
        for byte in BufReader::new(input).bytes() {
            let Ok(byte) = byte else { return };
            let answer = match byte {
                b'?' => self.report(),
                0x18 => self.reset(),
                // Real-time bytes the tests don't send.
                b'!' | b'~' | 0x80.. => continue,
                b'\n' => {
                    let text = String::from_utf8_lossy(&line).into_owned();
                    line.clear();
                    self.line(&text)
                }
                _ => {
                    line.push(byte);
                    continue;
                }
            };
            for text in answer {
                if self
                    .out
                    .write_all(format!("{text}\r\n").as_bytes())
                    .is_err()
                {
                    return;
                }
            }
        }
    }

    /// A report. While it homes, none unless `$10` asks for them; then Z rises 0.5 mm with
    /// each, at the seek rate.
    fn report(&mut self) -> Vec<String> {
        let feed = if self.state == "Home" {
            if !self.homing_reports {
                return Vec::new();
            }
            self.z += 0.5;
            500
        } else {
            0
        };
        let (state, x, z) = (self.state, self.x, self.z);
        vec![format!("<{state}|MPos:{x:.3},0.000,{z:.3}|FS:{feed},0>")]
    }

    /// A soft reset: while homing, `ALARM:6`, as grbl's documentation says; then the welcome.
    fn reset(&mut self) -> Vec<String> {
        if self.state != "Home" {
            return vec![WELCOME.into()];
        }
        self.state = "Alarm";
        let unlock = "[MSG:'$H'|'$X' to unlock]";
        vec!["ALARM:6".into(), WELCOME.into(), unlock.into()]
    }

    /// A line's answer: `$H` homes, after a report it pushes, as grblHAL's wiki says; `$X`
    /// unlocks; `$10=N` sets the reports; and a motion goes at once, or is refused in alarm.
    /// Anything else is `ok`.
    fn line(&mut self, text: &str) -> Vec<String> {
        if text == "$H" {
            if self.ends.pop().unwrap_or(true) {
                (self.state, self.x, self.z) = ("Idle", 0.0, 0.0);
                return vec!["ok".into()];
            }
            self.state = "Home";
            return vec![format!("<Home|MPos:{:.3},0.000,{:.3}>", self.x, self.z)];
        }
        if let Some(mask) = text.strip_prefix("$10=") {
            let mask: u32 = mask.parse().unwrap_or_default();
            self.homing_reports = mask & 1 << 12 != 0;
            return vec!["ok".into()];
        }
        let motion = text.starts_with('G') || text.starts_with("$J=");
        match text {
            "$X" if self.state == "Alarm" => {
                self.state = "Idle";
                vec!["[MSG:Caution: Unlocked]".into(), "ok".into()]
            }
            _ if motion && self.state == "Alarm" => vec!["error:9".into()],
            _ if motion => {
                let to = text
                    .split(' ')
                    .find_map(|w| w.strip_prefix('X')?.parse().ok());
                self.x = to.unwrap_or(self.x);
                vec!["ok".into()]
            }
            _ => vec!["ok".into()],
        }
    }
}
