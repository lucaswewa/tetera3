//! What a grblHAL controller says, read as grbl 1.1's and grblHAL's documentation describe
//! it: the welcome line, `$I`, `$$`, status reports, and the other lines. Each parser refuses
//! what it can't read, naming the field.

use std::collections::BTreeMap;
use std::fmt;

/// Why a line was refused: the field, and what is wrong with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    /// The field, by its name in the line: `MPos`, `FS`, `state`, `VER`, `$110`, ...
    pub field: String,
    /// What is wrong with it.
    pub message: String,
}

impl Refused {
    fn new(field: impl Into<String>, message: impl Into<String>) -> Self {
        let (field, message) = (field.into(), message.into());
        Self { field, message }
    }
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.field, self.message)
    }
}

impl std::error::Error for Refused {}

/// What a parser gives: the value, or why it was refused.
pub type Parsed<T> = Result<T, Refused>;

/// One line from the controller, by its kind.
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    /// `ok`: the line before was taken.
    Ok,
    /// `error:N`: the line before was refused.
    Error(u16),
    /// `ALARM:N`: the controller is in alarm.
    Alarm(u16),
    /// The welcome line, after a start or a reset.
    Welcome(Welcome),
    /// A status report, `<...>`.
    Report(Report),
    /// A bracketed line, `[KEY:value]`: `MSG`, `GC`, `VER`, `OPT`, and grblHAL's own.
    Message {
        /// Before the first colon.
        key: String,
        /// After it.
        value: String,
    },
    /// A setting, `$N=value`, as `$$` lists them.
    Setting {
        /// Its number.
        number: u16,
        /// Its value, as it came.
        value: String,
    },
    /// Anything else, such as a startup line's `>G54:ok`.
    Other(String),
}

/// Reads one line, without its line ending, from a controller with `axes` axes.
pub fn line(text: &str, axes: usize) -> Parsed<Line> {
    let text = text.trim_end_matches(['\r', '\n']);
    if text == "ok" {
        return Ok(Line::Ok);
    }
    if let Some(n) = text.strip_prefix("error:") {
        return code("error", n).map(Line::Error);
    }
    if let Some(n) = text.strip_prefix("ALARM:") {
        return code("ALARM", n).map(Line::Alarm);
    }
    if text.starts_with('<') {
        return Report::parse(text, axes).map(Line::Report);
    }
    if let Some(inner) = bracketed(text) {
        let (key, value) = inner.split_once(':').unwrap_or((inner, ""));
        let (key, value) = (key.into(), value.into());
        return Ok(Line::Message { key, value });
    }
    if let Some((n, value)) = text.strip_prefix('$').and_then(|t| t.split_once('='))
        && let Ok(number) = n.parse()
    {
        let value = value.into();
        return Ok(Line::Setting { number, value });
    }
    if text.starts_with("Grbl") {
        return Welcome::parse(text).map(Line::Welcome);
    }
    Ok(Line::Other(text.into()))
}

fn code(field: &str, n: &str) -> Parsed<u16> {
    n.parse()
        .map_err(|_| Refused::new(field, format!("'{n}' isn't a code")))
}

fn bracketed(text: &str) -> Option<&str> {
    text.strip_prefix('[')?.strip_suffix(']')
}

/// A version as grbl writes it: digits, a dot, digits, and maybe a letter, such as `1.1f`.
fn is_version(v: &str) -> bool {
    let v = v
        .strip_suffix(|c: char| c.is_ascii_lowercase())
        .unwrap_or(v);
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    v.split_once('.')
        .is_some_and(|(a, b)| digits(a) && digits(b))
}

/// The welcome line: grblHAL's `GrblHAL 1.1f ['$' or '$HELP' for help]`, or grbl's
/// `Grbl 1.1h ['$' for help]`, which grblHAL gives at a compatibility level above 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Welcome {
    /// `GrblHAL`, or `Grbl`.
    pub firmware: String,
    /// The version of grbl's protocol it follows, such as `1.1f`.
    pub version: String,
    /// The rest: how to ask for help.
    pub rest: String,
}

impl Welcome {
    /// Reads a welcome line.
    pub fn parse(text: &str) -> Parsed<Self> {
        let mut words = text.splitn(3, ' ');
        let firmware = words.next().unwrap_or_default();
        if !firmware.starts_with("Grbl") {
            return Err(Refused::new(
                "welcome",
                format!("'{text}' doesn't start with Grbl"),
            ));
        }
        let version = words.next().unwrap_or_default();
        if !is_version(version) {
            let why = format!("'{version}' isn't a version, such as 1.1f");
            return Err(Refused::new("version", why));
        }
        let (firmware, version) = (firmware.into(), version.into());
        Ok(Self {
            firmware,
            version,
            rest: words.next().unwrap_or_default().into(),
        })
    }
}

/// The machine states grbl 1.1 documents, and grblHAL's `Tool`, waiting for a tool change.
pub const STATES: [&str; 10] = [
    "Idle", "Run", "Hold", "Jog", "Alarm", "Door", "Check", "Home", "Sleep", "Tool",
];

/// The fields a report's parser checks, as grbl 1.1 documents them: the name, whether its
/// values are whole numbers, and the fewest and most of them, where 0 is the count of axes.
/// grblHAL asks a sender to ignore fields it doesn't know and to expect lists to grow, so
/// the parser checks no others, and only the fewest values of a list that may grow.
const CHECKED: [(&str, bool, usize, usize); 8] = [
    ("MPos", false, 0, 0),
    ("WPos", false, 0, 0),
    ("WCO", false, 0, 0),
    ("FS", false, 2, usize::MAX),
    ("F", false, 1, 1),
    ("Ov", true, 3, usize::MAX),
    ("Bf", true, 2, usize::MAX),
    ("Ln", true, 1, 1),
];

/// A status report, such as `<Idle|MPos:0.000,0.000,0.000|FS:0,0>`.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// The machine state, one of [`STATES`].
    pub state: &'static str,
    /// Its substate, such as `Hold:0`'s 0, if it has one.
    pub sub: Option<u16>,
    /// Where it is, in mm, an axis at a time: `MPos`, or `WPos` if it gives that.
    pub pos: Vec<f64>,
    /// Every field after the state, by name, with its value as it came, in order.
    pub fields: Vec<(String, String)>,
}

impl Report {
    /// Reads a report from a controller with `axes` axes. The state must come first, and a
    /// position, `MPos` or `WPos`, somewhere; each field in `CHECKED` must be well formed,
    /// and none may come twice.
    pub fn parse(text: &str, axes: usize) -> Parsed<Self> {
        let inner = text.strip_prefix('<').and_then(|t| t.strip_suffix('>'));
        let inner = inner.ok_or_else(|| Refused::new("report", format!("'{text}' isn't in <>")))?;
        let mut fields = inner.split('|');
        let first = fields.next().unwrap_or_default();
        let (name, sub) = first
            .split_once(':')
            .map_or((first, None), |(n, s)| (n, Some(s)));
        let state = STATES.into_iter().find(|s| *s == name);
        let state =
            state.ok_or_else(|| Refused::new("state", format!("'{name}' isn't a state")))?;
        let sub = sub.map(|s| s.parse()).transpose();
        let sub =
            sub.map_err(|_| Refused::new("state", format!("'{first}' has a bad substate")))?;
        let mut r = Report {
            state,
            sub,
            pos: Vec::new(),
            fields: Vec::new(),
        };
        for field in fields {
            let (key, value) = field.split_once(':').unwrap_or((field, ""));
            if r.get(key).is_some() {
                return Err(Refused::new(key, "is given twice"));
            }
            if let Some(&(_, whole, least, most)) = CHECKED.iter().find(|(n, ..)| *n == key) {
                let (least, most) = if least == 0 {
                    (axes, axes)
                } else {
                    (least, most)
                };
                let values = numbers(key, value, whole, least, most)?;
                if key.ends_with("Pos") && !r.pos.is_empty() {
                    return Err(Refused::new(key, "comes with another position"));
                } else if key.ends_with("Pos") {
                    r.pos = values;
                }
            }
            r.fields.push((key.into(), value.into()));
        }
        if r.pos.is_empty() {
            return Err(Refused::new("MPos", "missing, and WPos too"));
        }
        Ok(r)
    }

    /// The value of the field `name`, as it came, if the report has it.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// Whether it is in `state`, with substate `sub` if one is given.
    pub fn is(&self, state: &str, sub: Option<u16>) -> bool {
        self.state == state && (sub.is_none() || self.sub == sub)
    }

    /// Its state as the report gave it, such as `Hold:0`.
    pub fn state_text(&self) -> String {
        let sub = self.sub.map(|n| format!(":{n}")).unwrap_or_default();
        format!("{}{sub}", self.state)
    }
}

/// `value`'s numbers, comma-separated, each finite, and whole if `whole`: from `least` of
/// them to `most`.
fn numbers(field: &str, value: &str, whole: bool, least: usize, most: usize) -> Parsed<Vec<f64>> {
    let fine = |x: &f64| x.is_finite() && (!whole || (*x >= 0.0 && x.fract() == 0.0));
    let read = |v: &str| v.parse().ok().filter(fine);
    let one = |v: &str| read(v).ok_or_else(|| Refused::new(field, format!("'{v}' isn't a number")));
    let got = value.split(',').map(one).collect::<Parsed<Vec<f64>>>()?;
    if (least..=most).contains(&got.len()) {
        return Ok(got);
    }
    let want = if least == most {
        format!("{least}")
    } else {
        format!("at least {least}")
    };
    let s = if got.len() == 1 { "" } else { "s" };
    Err(Refused::new(
        field,
        format!("{} value{s}, not {want}", got.len()),
    ))
}

/// The settings `$$` lists, by number, each value as it came: grblHAL has settings that
/// aren't numbers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Settings(pub BTreeMap<u16, String>);

/// One axis's settings, in grbl's units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AxisSettings {
    /// `$100` for the first axis, `$101` the next, and so on: its steps a mm.
    pub steps_per_mm: f64,
    /// From `$110`: its fastest rate, in mm/min.
    pub max_rate: f64,
    /// From `$120`: its acceleration, in mm/s².
    pub acceleration: f64,
    /// From `$130`: its travel, in mm.
    pub travel: f64,
}

impl Settings {
    /// Reads `$$`'s lines, `$N=value` each, leaving out the others, such as its `ok`.
    pub fn parse<'a>(lines: impl IntoIterator<Item = &'a str>) -> Parsed<Self> {
        let mut settings = BTreeMap::new();
        for text in lines.into_iter().map(|t| t.trim_end()) {
            let Some(rest) = text.strip_prefix('$') else {
                continue;
            };
            let (n, value) = rest.split_once('=').unwrap_or((rest, ""));
            let n: u16 = n
                .parse()
                .map_err(|_| Refused::new(text, "isn't $N=value"))?;
            if settings.insert(n, value.to_string()).is_some() {
                return Err(Refused::new(format!("${n}"), "is given twice"));
            }
        }
        Ok(Self(settings))
    }

    /// Setting `n` as a number: refused, naming it, if it is missing or isn't one.
    pub fn number(&self, n: u16) -> Parsed<f64> {
        let field = format!("${n}");
        let value = self
            .0
            .get(&n)
            .ok_or_else(|| Refused::new(&field, "missing"))?;
        let x = value.parse::<f64>().ok().filter(|x| x.is_finite());
        x.ok_or_else(|| Refused::new(&field, format!("'{value}' isn't a number")))
    }

    /// Setting `n` as a whole number, such as a mask of bits.
    pub fn mask(&self, n: u16) -> Parsed<u32> {
        let x = self.number(n)?;
        let whole = x >= 0.0 && x.fract() == 0.0 && x <= f64::from(u32::MAX);
        let why = || Refused::new(format!("${n}"), format!("{x} isn't a whole number"));
        if whole { Ok(x as u32) } else { Err(why()) }
    }

    /// Axis `i`'s settings, from 0 for X; each above zero, but its travel, which may be zero.
    pub fn axis(&self, i: u16) -> Parsed<AxisSettings> {
        let above = |n: u16, zero_ok: bool| {
            let x = self.number(n)?;
            let fine = x > 0.0 || (zero_ok && x == 0.0);
            let why = || Refused::new(format!("${n}"), format!("{x} isn't above zero"));
            if fine { Ok(x) } else { Err(why()) }
        };
        Ok(AxisSettings {
            steps_per_mm: above(100 + i, false)?,
            max_rate: above(110 + i, false)?,
            acceleration: above(120 + i, false)?,
            travel: above(130 + i, true)?,
        })
    }
}

/// What `$I` says of the build: `[VER:…]`, `[OPT:…]`, and grblHAL's further lines.
#[derive(Debug, Clone, PartialEq)]
pub struct BuildInfo {
    /// The version of grbl's protocol it follows, such as `1.1f`.
    pub version: String,
    /// The build's date, `YYYYMMDD`.
    pub date: String,
    /// The name after the version, if the build has one.
    pub name: String,
    /// `OPT`'s letters: the options built in.
    pub options: String,
    /// `OPT`'s numbers: the planner's blocks and the receive buffer's bytes, then grblHAL's
    /// axes and tools.
    pub sizes: Vec<u32>,
    /// grblHAL's further lines, by key, in order: `AXS`, `NEWOPT`, `FIRMWARE`, `DRIVER`,
    /// `BOARD`, `PLUGIN` and others.
    pub more: Vec<(String, String)>,
}

impl BuildInfo {
    /// Reads `$I`'s lines, or `$I+`'s; `VER` and `OPT` must be among them.
    pub fn parse<'a>(lines: impl IntoIterator<Item = &'a str>) -> Parsed<Self> {
        let (mut ver, mut opt, mut more) = (None, None, Vec::new());
        for inner in lines.into_iter().filter_map(|t| bracketed(t.trim_end())) {
            let (key, value) = inner.split_once(':').unwrap_or((inner, ""));
            match key {
                "VER" => ver = Some(value),
                "OPT" => opt = Some(value),
                _ => more.push((key.to_string(), value.to_string())),
            }
        }
        let ver = ver.ok_or_else(|| Refused::new("VER", "missing"))?;
        let (full, name) = ver.split_once(':').unwrap_or((ver, ""));
        let date = |d: &str| d.len() == 8 && d.chars().all(|c| c.is_ascii_digit());
        let split = full
            .rsplit_once('.')
            .filter(|(v, d)| is_version(v) && date(d));
        let why = || Refused::new("VER", format!("'{ver}' isn't a version and a date"));
        let (version, date) = split.ok_or_else(why)?;
        let opt = opt.ok_or_else(|| Refused::new("OPT", "missing"))?;
        let mut parts = opt.split(',');
        let options = parts.next().unwrap_or_default().to_string();
        let number = |n: &str| {
            n.parse()
                .map_err(|_| Refused::new("OPT", format!("'{n}' isn't a number")))
        };
        let sizes = parts.map(number).collect::<Parsed<Vec<u32>>>()?;
        if sizes.len() < 2 {
            return Err(Refused::new(
                "OPT",
                format!("'{opt}' lacks the buffers' sizes"),
            ));
        }
        let (version, date, name) = (version.into(), date.into(), name.into());
        Ok(Self {
            version,
            date,
            name,
            options,
            sizes,
            more,
        })
    }

    /// The value of its first further line with `key`.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.more
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// How many axes it has: from `AXS`, else `OPT`'s third number, else 3.
    pub fn axes(&self) -> usize {
        let axs = self
            .get("AXS")
            .and_then(|v| v.split(':').next()?.parse().ok());
        axs.or(self.sizes.get(2).map(|&n| n as usize)).unwrap_or(3)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused<T: fmt::Debug>(got: Parsed<T>) -> String {
        got.expect_err("refused").field
    }

    #[test]
    fn the_welcome_lines() {
        let w = Welcome::parse("GrblHAL 1.1f ['$' or '$HELP' for help]").unwrap();
        assert_eq!(
            (w.firmware.as_str(), w.version.as_str()),
            ("GrblHAL", "1.1f")
        );
        assert_eq!(w.rest, "['$' or '$HELP' for help]");
        let w = Welcome::parse("Grbl 1.1h ['$' for help]").unwrap();
        assert_eq!((w.firmware.as_str(), w.version.as_str()), ("Grbl", "1.1h"));
        assert_eq!(refused(Welcome::parse("Hello 1.1f")), "welcome");
        assert_eq!(refused(Welcome::parse("GrblHAL")), "version");
        assert_eq!(
            refused(Welcome::parse("GrblHAL v1 ['$' for help]")),
            "version"
        );
        assert_eq!(refused(Welcome::parse("GrblHAL 1.f")), "version");
    }

    #[test]
    fn each_kind_of_line() {
        let at = |t: &str| line(t, 3).unwrap();
        assert_eq!(at("ok\r"), Line::Ok);
        assert_eq!(at("error:9"), Line::Error(9));
        assert_eq!(at("ALARM:3"), Line::Alarm(3));
        let msg = Line::Message {
            key: "MSG".into(),
            value: "Caution: Unlocked".into(),
        };
        assert_eq!(at("[MSG:Caution: Unlocked]"), msg);
        let set = Line::Setting {
            number: 110,
            value: "500.000".into(),
        };
        assert_eq!(at("$110=500.000"), set);
        assert_eq!(at("$N0=G54"), Line::Other("$N0=G54".into()));
        assert_eq!(at(">G54:ok"), Line::Other(">G54:ok".into()));
        assert!(matches!(
            at("GrblHAL 1.1f ['$' or '$HELP' for help]"),
            Line::Welcome(_)
        ));
        assert!(matches!(
            at("<Idle|MPos:0.000,0.000,0.000|FS:0,0>"),
            Line::Report(_)
        ));
        assert_eq!(refused(line("error:x", 3)), "error");
        assert_eq!(refused(line("ALARM:", 3)), "ALARM");
        assert_eq!(refused(line("<Idle|FS:0,0>", 3)), "MPos");
    }

    #[test]
    fn a_report_with_every_field() {
        let text = "<Hold:0|MPos:1.000,-2.500,0.000|Bf:35,1023|Ln:12|FS:0,0,0|Pn:XZ|\
                    WCO:0.000,0.000,1.000|Ov:100,100,100|A:S|H:1,7|MPG:0>";
        let r = Report::parse(text, 3).unwrap();
        assert!(r.is("Hold", Some(0)) && r.is("Hold", None) && !r.is("Hold", Some(1)));
        assert_eq!(
            (r.state_text(), r.pos.clone()),
            ("Hold:0".into(), vec![1.0, -2.5, 0.0])
        );
        let names: Vec<&str> = r.fields.iter().map(|(k, _)| k.as_str()).collect();
        let all = ["MPos", "Bf", "Ln", "FS", "Pn", "WCO", "Ov", "A", "H", "MPG"];
        assert_eq!(names, all);
        assert_eq!(
            (r.get("Pn"), r.get("H"), r.get("WPos")),
            (Some("XZ"), Some("1,7"), None)
        );
        let r = Report::parse("<Jog|WPos:0,0,0,90|F:500|Flag>", 4).unwrap();
        assert!(r.is("Jog", None) && r.sub.is_none() && r.get("MPos").is_none());
        assert_eq!(
            (r.pos[3], r.get("F"), r.get("Flag")),
            (90.0, Some("500"), Some(""))
        );
    }

    #[test]
    fn a_report_with_a_field_missing_or_malformed_is_refused_by_its_name() {
        let cases = [
            ("Idle|MPos:0,0,0", "report"),
            ("<>", "state"),
            ("<Walking|MPos:0,0,0>", "state"),
            ("<Hold:x|MPos:0,0,0>", "state"),
            ("<Idle|FS:0,0>", "MPos"),
            ("<Idle|MPos:1.0,x,3.0>", "MPos"),
            ("<Idle|MPos:1.0,2.0>", "MPos"),
            ("<Idle|MPos:1,2,3,4>", "MPos"),
            ("<Idle|MPos:0,0,inf>", "MPos"),
            ("<Idle|MPos>", "MPos"),
            ("<Idle|WPos:0,0,0|MPos:0,0,0>", "MPos"),
            ("<Idle|MPos:0,0,0|WPos:0,0,0>", "WPos"),
            ("<Idle|MPos:0,0,0|FS:0>", "FS"),
            ("<Idle|MPos:0,0,0|FS:0,0|FS:0,0>", "FS"),
            ("<Idle|MPos:0,0,0|F:1,2>", "F"),
            ("<Idle|MPos:0,0,0|WCO:0,0>", "WCO"),
            ("<Idle|MPos:0,0,0|Ov:100,100>", "Ov"),
            ("<Idle|MPos:0,0,0|Ov:100,-1,100>", "Ov"),
            ("<Idle|MPos:0,0,0|Bf:15>", "Bf"),
            ("<Idle|MPos:0,0,0|Ln:x>", "Ln"),
        ];
        for (text, field) in cases {
            assert_eq!(refused(Report::parse(text, 3)), field, "{text}");
        }
        let why = |text: &str| Report::parse(text, 3).unwrap_err().to_string();
        assert_eq!(why("<Idle|MPos:0,0,x>"), "MPos: 'x' isn't a number");
        assert_eq!(
            why("<Idle|MPos:0,0,0|Bf:15>"),
            "Bf: 1 value, not at least 2"
        );
        assert_eq!(why("<Idle|MPos:0,0>"), "MPos: 2 values, not 3");
    }

    const SETTINGS: &str = "$0=10.0\n$10=511\n$22=0\n$23=0\n$27=1.500\n$100=250.000\n\
        $101=250.000\n$102=250.000\n$110=500.000\n$111=500.000\n$112=500.000\n$120=10.000\n\
        $121=10.000\n$122=10.000\n$130=200.000\n$131=200.000\n$132=0.000\n$300=grblHAL\n\
        $341=0\nok";

    /// `SETTINGS`, with setting `n`'s line changed to `line`, or left out if it is empty.
    fn with(n: u16, line: &str) -> Settings {
        let mine = format!("${n}=");
        let lines = SETTINGS.lines().filter(|l| !l.starts_with(&mine));
        Settings::parse(lines.chain(Some(line).filter(|l| !l.is_empty()))).unwrap()
    }

    #[test]
    fn the_settings() {
        let s = Settings::parse(SETTINGS.lines()).unwrap();
        assert_eq!(
            (s.0.len(), s.mask(10), s.number(27)),
            (19, Ok(511), Ok(1.5))
        );
        let name = s.number(300).unwrap_err().to_string();
        assert_eq!(
            (s.0[&300].as_str(), name.as_str()),
            ("grblHAL", "$300: 'grblHAL' isn't a number")
        );
        let x = AxisSettings {
            steps_per_mm: 250.0,
            max_rate: 500.0,
            acceleration: 10.0,
            travel: 200.0,
        };
        assert_eq!(s.axis(0), Ok(x));
        assert_eq!(s.axis(2).map(|z| z.travel), Ok(0.0));
        assert_eq!(refused(s.axis(3)), "$103");
        assert_eq!(refused(s.mask(27)), "$27");
        let fast = with(110, "$110=fast").axis(0).unwrap_err().to_string();
        assert_eq!(fast, "$110: 'fast' isn't a number");
        assert_eq!(refused(with(120, "$120=0").axis(0)), "$120");
        assert_eq!(refused(with(100, "$100=-250").axis(0)), "$100");
        assert_eq!(refused(with(131, "").axis(1)), "$131");
        assert_eq!(refused(Settings::parse(["$1x0=5"])), "$1x0=5");
        assert_eq!(refused(Settings::parse(["$110=1", "$110=2"])), "$110");
    }

    const INFO: &str = "[VER:1.1f.20261215:]\n[OPT:VNMSL,35,1024,3,0]\n[AXS:3:XYZ]\n\
        [NEWOPT:ENUMS,RT+,HOME,SED]\n[FIRMWARE:grblHAL]\n[DRIVER:Simulator]\nok";

    #[test]
    fn the_build_info() {
        let b = BuildInfo::parse(INFO.lines()).unwrap();
        assert_eq!(
            (b.version.as_str(), b.date.as_str(), b.name.as_str()),
            ("1.1f", "20261215", "")
        );
        assert_eq!(
            (b.options.as_str(), b.sizes.clone()),
            ("VNMSL", vec![35, 1024, 3, 0])
        );
        assert_eq!(
            (b.get("FIRMWARE"), b.get("DRIVER"), b.axes()),
            (Some("grblHAL"), Some("Simulator"), 3)
        );
        let grbl = BuildInfo::parse(["[VER:1.1h.20190825:My mill]", "[OPT:V,15,128]"]).unwrap();
        assert_eq!((grbl.name.as_str(), grbl.axes()), ("My mill", 3));
        let six = BuildInfo::parse(["[VER:1.1f.20261215:]", "[OPT:V,35,1024,6]"]).unwrap();
        assert_eq!(six.axes(), 6);
        let with = |a: &str, b: &str| refused(BuildInfo::parse([a, b]));
        assert_eq!(with("[OPT:V,15,128]", "ok"), "VER");
        assert_eq!(with("[VER:1.1f:]", "[OPT:V,15,128]"), "VER");
        assert_eq!(with("[VER:1.1f.2026:]", "[OPT:V,15,128]"), "VER");
        assert_eq!(with("[VER:1.1f.20261215:]", "ok"), "OPT");
        assert_eq!(with("[VER:1.1f.20261215:]", "[OPT:V,many,128]"), "OPT");
        assert_eq!(with("[VER:1.1f.20261215:]", "[OPT:V,15]"), "OPT");
    }
}
