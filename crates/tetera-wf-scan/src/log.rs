//! The scan's log (microscope's `ScanLog`, P35): each line said through the run's context,
//! so that the job's log carries it, and kept with its time, in UTC, to be attached to the
//! scan's dataset as `scan.log` once it ends.

use tetera_ext_api::core::UtcTime;
use tetera_ext_api::workflow::Context;

/// The artifact the log is kept as.
pub const SCAN_LOG: &str = "scan.log";

/// A scan's log, as it is said.
pub struct ScanLog<'c, 'a> {
    ctx: &'c Context<'a>,
    lines: Vec<String>,
}

impl<'c, 'a> ScanLog<'c, 'a> {
    /// An empty log, said through `ctx`.
    pub fn new(ctx: &'c Context<'a>) -> Self {
        Self {
            ctx,
            lines: Vec::new(),
        }
    }

    /// Says `message`, and keeps it.
    pub fn info(&mut self, message: impl Into<String>) {
        let message = message.into();
        self.keep(&message);
        self.ctx.info(message);
    }

    /// Says `message` as a warning, and keeps it.
    pub fn warn(&mut self, message: impl Into<String>) {
        let message = message.into();
        self.keep(&message);
        self.ctx.warn(message);
    }

    /// Keeps `message` with its time.
    fn keep(&mut self, message: &str) {
        self.lines.push(line(self.ctx.clock().stamp().utc, message));
    }

    /// The log as `scan.log` holds it: each line with its time, ending with a new line.
    pub fn text(&self) -> String {
        let mut text = self.lines.join("\n");
        if !text.is_empty() {
            text.push('\n');
        }
        text
    }
}

/// `message` as a line of the log: `2026-12-31T10:00:00.123Z  <message>`, to the
/// millisecond.
pub fn line(at: UtcTime, message: &str) -> String {
    let at = at.to_string();
    // The time to the millisecond: its seconds' fraction cut to three places.
    let at = match at.split_once('.') {
        Some((whole, fraction)) => {
            let digits: String = fraction.chars().take_while(char::is_ascii_digit).collect();
            format!("{whole}.{:0<3}Z", &digits[..digits.len().min(3)])
        }
        None => at.trim_end_matches('Z').to_owned() + ".000Z",
    };
    format!("{at}  {message}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_its_time_to_the_millisecond_then_its_words() {
        let at = UtcTime::from_unix_nanos(1_798_711_200_123_456_789);
        assert_eq!(line(at, "Site 0"), "2026-12-31T10:00:00.123Z  Site 0");
        let whole = UtcTime::from_unix_nanos(1_798_711_200_000_000_000);
        assert_eq!(line(whole, "began"), "2026-12-31T10:00:00.000Z  began");
        let tenth = UtcTime::from_unix_nanos(1_798_711_200_100_000_000);
        assert_eq!(line(tenth, "a"), "2026-12-31T10:00:00.100Z  a");
    }
}
