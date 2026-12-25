//! `[network]` read, the address chosen without binding it, and the token made once and
//! kept in its file, in a folder restricted on every start.

use super::*;
use std::collections::BTreeSet;
use std::path::Path;
use std::process::{Command, Stdio};
use tetera_ext_api::core::ErrorKind;

/// A folder of the test's own in the temporary folder, made empty, and removed when it drops:
/// a data root.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("tetera-network-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn folders(&self) -> Folders {
        Folders::in_root(&self.0)
    }

    fn token_file(&self) -> PathBuf {
        token_file(&self.folders())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `[network]`'s `text`, read as the configuration reads it.
fn read(text: &str) -> std::result::Result<Settings, String> {
    toml::from_str(text).map_err(|e| e.to_string())
}

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

#[test]
fn by_default_it_is_m1s_loopback_alone_and_anyone_may_call() {
    assert_eq!(Settings::default(), Settings::on(LOOPBACK));
    assert_eq!(read(""), Ok(Settings::default()), "an empty table");
    let network = Network::new(
        &Settings::default(),
        &Folders::in_root(Path::new(r"D:\data")),
    )
    .expect("no file is asked for");
    assert_eq!(network.address(5000), "127.0.0.1:5000".parse().unwrap());
    assert!(!network.asks_for_token());
    let default = Network::default();
    assert_eq!(default.address(5000), "127.0.0.1:5000".parse().unwrap());
    assert!(!default.asks_for_token());
}

#[test]
fn an_address_beyond_loopback_asks_every_caller_for_the_token() {
    for (address, token) in [
        ("0.0.0.0", true),
        ("192.168.1.20", true),
        ("10.0.0.7", true),
        ("::", true),
        ("fe80::1", true),
        ("127.0.0.1", false),
        ("127.0.0.2", false),
        ("::1", false),
        // IPv6's way of writing an IPv4 address is read as that address.
        ("::ffff:127.0.0.1", false),
        ("::ffff:192.168.1.20", true),
        (" 0.0.0.0 ", true),
    ] {
        let settings = read(&format!("address = \"{address}\"\n")).unwrap();
        assert_eq!(settings.address, ip(address.trim()), "{address}");
        assert_eq!(settings.token, token, "{address}");
        assert_eq!(settings, Settings::on(ip(address.trim())), "{address}");
        assert_eq!(on_loopback(ip(address.trim())), !token, "{address}");
    }
}

#[test]
fn on_loopback_the_token_is_asked_for_when_the_file_says_so() {
    assert_eq!(read("token = true\n"), Ok(Settings::default().with_token()));
    assert_eq!(read("token = false\n"), Ok(Settings::default()));
    let lab = read("address = \"0.0.0.0\"\ntoken = true\n").unwrap();
    assert_eq!(lab, Settings::on(ip("0.0.0.0")));
    assert_eq!(
        lab,
        Settings::on(ip("0.0.0.0")).with_token(),
        "beyond loopback, always"
    );
}

#[test]
fn what_wont_do_is_refused_saying_why() {
    let e = read("address = \"0.0.0.0\"\ntoken = false\n").unwrap_err();
    assert!(
        e.contains("on 0.0.0.0") && e.contains("lab's network"),
        "{e}"
    );
    assert!(e.contains("`token = false` is for loopback alone"), "{e}");
    for (address, why) in [
        ("localhost", "the address `localhost` isn't an IP address"),
        (
            "0.0.0.0:5000",
            "the address `0.0.0.0:5000` isn't an IP address",
        ),
        ("", "the address `` isn't an IP address"),
        ("[::1]", "isn't an IP address"),
    ] {
        let e = read(&format!("address = \"{address}\"\n")).unwrap_err();
        assert!(e.contains(why), "{address}: {e}");
        assert!(
            e.contains("0.0.0.0 for every IPv4 network"),
            "{address}: {e}"
        );
    }
    let e = read("address = 5000\n").unwrap_err();
    assert!(e.contains("address"), "{e}");
    let e = read("port = 5000\n").unwrap_err();
    assert!(e.contains("port"), "{e}");
    let e = read("token = \"yes\"\n").unwrap_err();
    assert!(e.contains("token"), "{e}");
    // Settings made in code are refused the same way, before any file is asked for.
    let scratch = Scratch::new("refused");
    let open = Settings {
        address: ip("0.0.0.0"),
        token: false,
    };
    let e = Network::new(&open, &scratch.folders()).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument, "{e}");
    assert!(e.message().contains("lab's network"), "{e}");
    assert!(!scratch.token_file().exists(), "no token was made");
}

#[test]
fn the_address_is_chosen_at_the_port_asked_without_binding_it() {
    let scratch = Scratch::new("address");
    for (settings, port, want) in [
        (Settings::default(), 5000, "127.0.0.1:5000"),
        (Settings::default(), 0, "127.0.0.1:0"),
        (Settings::default().with_token(), 5003, "127.0.0.1:5003"),
        (Settings::on(ip("0.0.0.0")), 5000, "0.0.0.0:5000"),
        (Settings::on(ip("192.168.1.20")), 0, "192.168.1.20:0"),
        (Settings::on(ip("::")), 5000, "[::]:5000"),
        (Settings::on(ip("::1")), 5000, "[::1]:5000"),
    ] {
        let network = Network::new(&settings, &scratch.folders()).unwrap();
        let chosen = network.address(port);
        assert_eq!(chosen, want.parse::<SocketAddr>().unwrap(), "{settings:?}");
        assert_eq!(network.asks_for_token(), settings.token, "{settings:?}");
    }
}

#[test]
fn the_tokens_file_is_made_on_the_first_start_that_needs_one_and_kept() {
    let scratch = Scratch::new("kept");
    let file = scratch.token_file();
    assert_eq!(file, scratch.0.join("network").join("token.txt"));
    // A start that needs none makes none.
    Network::new(&Settings::default(), &scratch.folders()).unwrap();
    assert!(!file.exists());
    let first = Network::new(&Settings::default().with_token(), &scratch.folders()).unwrap();
    let text = std::fs::read_to_string(&file).expect("made");
    let (token, _) = first.token.clone().expect("a token");
    assert_eq!(text, format!("{}\n", token.secret()));
    let made = std::fs::metadata(&file).unwrap().modified().unwrap();
    // Read on every start after, and never written again: the same token, in the same file.
    for settings in [
        Settings::default().with_token(),
        Settings::on(ip("0.0.0.0")),
    ] {
        let again = Network::new(&settings, &scratch.folders()).unwrap();
        assert_eq!(again.token.as_ref().map(|(t, _)| t), Some(&token));
        assert_eq!(again.token.as_ref().map(|(_, f)| f), Some(&file));
    }
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    assert_eq!(std::fs::metadata(&file).unwrap().modified().unwrap(), made);
    // Deleted, it is made again, with a new token.
    std::fs::remove_file(&file).unwrap();
    let renewed = Network::new(&Settings::default().with_token(), &scratch.folders()).unwrap();
    let (new, _) = renewed.token.expect("a token");
    assert_ne!(new, token);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        format!("{}\n", new.secret())
    );
}

/// Windows' own `icacls`, by its full path, as the tests set and read permissions with it.
fn icacls() -> Command {
    let system = PathBuf::from(std::env::var_os("SystemRoot").expect("Windows")).join("System32");
    let mut command = Command::new(system.join("icacls.exe"));
    command.current_dir(system).stdin(Stdio::null());
    command
}

/// Sets `path`'s permissions with `icacls`, as an administrator might.
fn set(path: &Path, args: &[&str]) {
    let output = icacls().arg(path).args(args).output().unwrap();
    assert!(
        output.status.success(),
        "icacls {} {args:?}: {}",
        path.display(),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// `path`'s permissions, as `icacls /save` writes them in SDDL, into a file of the data root's
/// own: the DACL's flags, with `P` if it inherits nothing, and its entries.
fn permissions(path: &Path, scratch: &Scratch) -> (String, BTreeSet<String>) {
    let saved = scratch.0.join("saved.acl");
    let output = icacls()
        .arg(path)
        .arg("/save")
        .arg(&saved)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let bytes = std::fs::read(&saved).unwrap();
    std::fs::remove_file(&saved).unwrap();
    // UTF-16, as `icacls` writes it: the path's name, then its DACL.
    let (pairs, _) = bytes.as_chunks::<2>();
    let units: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    let text = String::from_utf16(&units).unwrap();
    let dacl = (text.lines())
        .find_map(|line| line.trim().strip_prefix("D:"))
        .unwrap_or_else(|| panic!("no DACL in {text:?}"));
    let (flags, entries) = dacl.split_once('(').unwrap_or((dacl, ""));
    let entries = (entries.trim_end_matches(')').split(")("))
        .filter(|entry| !entry.is_empty())
        .map(str::to_owned)
        .collect();
    (flags.to_owned(), entries)
}

/// The token's folder's entries, restricted: full control, inherited by what it holds, for
/// LocalSystem, the administrators, and its owner.
const RESTRICTED: [&str; 3] = ["A;OICI;FA;;;SY", "A;OICI;FA;;;BA", "A;OICI;FA;;;OW"];

/// The token file's entries, in its folder restricted: the same three, inherited.
const INHERITED: [&str; 3] = ["A;ID;FA;;;SY", "A;ID;FA;;;BA", "A;ID;FA;;;OW"];

/// `three` as a set, as [`permissions`] reads entries.
fn entries(three: [&str; 3]) -> BTreeSet<String> {
    BTreeSet::from(three.map(str::to_owned))
}

/// That the token's folder in `scratch` inherits nothing and grants the three alone, and its
/// file the same three, inherited: so no other user of the PC may read the token.
fn assert_restricted(scratch: &Scratch) {
    let file = scratch.token_file();
    let (flags, granted) = permissions(file.parent().unwrap(), scratch);
    assert!(
        flags.contains('P'),
        "the folder inherits nothing: D:{flags}"
    );
    assert_eq!(granted, entries(RESTRICTED), "the folder");
    let (_, granted) = permissions(&file, scratch);
    assert_eq!(granted, entries(INHERITED), "the file");
}

#[test]
fn the_tokens_folder_is_restricted_and_its_file_with_it() {
    let scratch = Scratch::new("restricted");
    let first = Network::new(&Settings::default().with_token(), &scratch.folders()).unwrap();
    assert_restricted(&scratch);
    // The account that made it goes on reading it, as its owner, elevated or not.
    let again = Network::new(&Settings::default().with_token(), &scratch.folders()).unwrap();
    assert_eq!(
        again.token.map(|(token, _)| token),
        first.token.map(|(token, _)| token)
    );
    assert_restricted(&scratch);
}

#[test]
fn every_start_restricts_the_folder_again_and_a_token_written_by_hand_with_it() {
    let scratch = Scratch::new("restricted-again");
    let file = scratch.token_file();
    let folder = file.parent().unwrap().to_owned();
    // Written by hand, in a folder made by hand, which inherits the data root's permissions.
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(&file, "lab-instrument-17\n").unwrap();
    let (flags, _) = permissions(&folder, &scratch);
    assert!(!flags.contains('P'), "D:{flags}");
    let network = Network::new(&Settings::default().with_token(), &scratch.folders()).unwrap();
    let (token, _) = network.token.expect("a token");
    assert_eq!(token.secret(), "lab-instrument-17");
    assert_restricted(&scratch);
    // Reset, as a repair might reset it, it inherits the data root's again; the next start
    // sheds them.
    set(&folder, &["/reset"]);
    let (_, reset) = permissions(&file, &scratch);
    assert_ne!(reset, entries(INHERITED), "{reset:?}");
    let again = Network::new(&Settings::default().with_token(), &scratch.folders()).unwrap();
    assert_eq!(again.token.map(|(token, _)| token), Some(token));
    assert_restricted(&scratch);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "lab-instrument-17\n"
    );
}

#[test]
fn no_token_is_written_or_read_in_a_folder_that_cant_be_restricted() {
    let scratch = Scratch::new("unrestricted");
    let file = scratch.token_file();
    let folder = file.parent().unwrap().to_owned();
    std::fs::create_dir_all(&folder).unwrap();
    // Its owner, the test's account, may change what it holds but not its permissions: as a
    // server finds a folder whose permissions aren't its account's to change.
    set(
        &folder,
        &["/inheritance:r", "/grant:r", "*S-1-3-4:(OI)(CI)M"],
    );
    let e = Network::new(&Settings::default().with_token(), &scratch.folders()).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Internal, "{e}");
    let said = e.message();
    let named = format!(
        "the token's folder {} can't be restricted",
        folder.display()
    );
    assert!(said.contains(&named), "{said}");
    assert!(
        said.contains("so the server keeps no token there"),
        "{said}"
    );
    // In `icacls`'s own words, as it says them again.
    let again = folder::icacls(&folder).output().unwrap();
    assert!(!again.status.success());
    let words: Vec<String> = [&again.stderr, &again.stdout]
        .into_iter()
        .flat_map(|out| {
            (String::from_utf8_lossy(out).lines())
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(!words.is_empty());
    for line in &words {
        assert!(said.contains(line.as_str()), "{line:?} in {said}");
    }
    assert!(!file.exists(), "no token is written");
    // Nor is a token there read.
    std::fs::write(&file, "lab-instrument-17\n").unwrap();
    let e = Network::new(&Settings::default().with_token(), &scratch.folders()).unwrap_err();
    assert!(e.message().contains(&named), "{e}");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "lab-instrument-17\n",
        "left as it is"
    );
}

#[test]
fn a_token_made_is_32_hexadecimal_digits_from_the_systems_random_numbers() {
    let tokens: Vec<Token> = (0..8).map(|_| Token::new().unwrap()).collect();
    for token in &tokens {
        let secret = token.secret();
        assert_eq!(secret.len(), 32, "{secret}");
        assert!(
            secret
                .chars()
                .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)),
            "{secret}"
        );
        assert_eq!(Token::parse(secret).as_ref(), Ok(token), "a made one reads");
    }
    for (i, a) in tokens.iter().enumerate() {
        for b in &tokens[i + 1..] {
            assert_ne!(a, b);
        }
    }
}

#[test]
fn a_token_written_by_hand_is_taken_if_a_header_can_carry_it() {
    for (text, token) in [
        ("lab-instrument-17\n", "lab-instrument-17"),
        ("  lab-instrument-17  \r\n", "lab-instrument-17"),
        ("\u{feff}lab-instrument-17\r\n", "lab-instrument-17"),
        ("Zm9vYmFyYmF6cXV4cXV1eA==", "Zm9vYmFyYmF6cXV4cXV1eA=="),
        ("a.b_c~d+e/f-0123456789", "a.b_c~d+e/f-0123456789"),
        ("0123456789abcdef", "0123456789abcdef"),
    ] {
        let read = Token::parse(text).map(|t| t.secret().to_owned());
        assert_eq!(read, Ok(token.to_owned()), "{text:?}");
    }
    let header = "it holds more than a token: one line of letters, digits, and - . _ ~ + /, as \
                  a header carries one (RFC 6750)";
    for (text, why) in [
        ("", "it is empty"),
        (" \r\n", "it is empty"),
        ("\u{feff}", "it is empty"),
        (
            "0123456789abcde",
            "its token has 15 characters, and a token needs 16 or more",
        ),
        ("lab instrument seventeen", header),
        ("lab-instrument-17\nlab-instrument-18", header),
        ("lab=instrument=seventeen", header),
        ("================", header),
        ("lab-instrument-é7", header),
        ("\"lab-instrument-17\"", header),
    ] {
        let read = Token::parse(text).map(|t| t.secret().to_owned());
        assert_eq!(read, Err(why.to_owned()), "{text:?}");
    }
}

#[test]
fn a_file_that_wont_do_is_refused_naming_it_and_never_what_it_holds() {
    let scratch = Scratch::new("refused-file");
    let file = scratch.token_file();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "the owner's secret words").unwrap();
    let e = Network::new(&Settings::default().with_token(), &scratch.folders()).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument, "{e}");
    let said = e.to_string();
    assert!(said.contains(&file.display().to_string()), "{said}");
    assert!(said.contains("it holds more than a token"), "{said}");
    assert!(
        said.contains("Delete it, and the next start makes another"),
        "{said}"
    );
    assert!(
        !said.contains("secret"),
        "it never says what the file holds: {said}"
    );
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "the owner's secret words",
        "a file that won't do is left as it is"
    );
    // One that won't open, as a folder in its place won't, is refused too.
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    let e = Network::new(&Settings::default().with_token(), &scratch.folders()).unwrap_err();
    assert!(e.message().contains("won't open"), "{e}");
    assert!(e.message().contains(&file.display().to_string()), "{e}");
}

#[test]
fn a_token_never_prints() {
    let scratch = Scratch::new("printed");
    let network = Network::new(&Settings::default().with_token(), &scratch.folders()).unwrap();
    let (token, _) = network.token.clone().unwrap();
    assert_eq!(format!("{token:?}"), "Token(..)");
    let printed = format!("{network:?}");
    assert!(!printed.contains(token.secret()), "{printed}");
    assert!(printed.contains("Token(..)"), "{printed}");
}
