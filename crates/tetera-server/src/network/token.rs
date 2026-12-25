//! The token every caller gives on the lab's network (ADR-0033): made from the system's
//! random numbers on the first start that needs one, kept in its file in the data root, and
//! read from there on every start after.
//!
//! - **The file** is `network\token.txt` in the data root, a folder of its own, restricted on
//!   every start before the token is read or written ([`super::folder`]): LocalSystem, the
//!   administrators, and the file's owner may read it, and no one else.
//! - **What it holds:** the token alone, on one line. One the server made is 32 lowercase
//!   hexadecimal digits, 128 bits from the system's random numbers. An administrator may write
//!   another in its place, if a header can carry it and it is long enough to resist guessing
//!   ([`Token::parse`]).
//! - **Made once and kept:** a start that finds the file reads it, and never writes it. A
//!   file deleted is made again, with a new token, at the next start that needs one: so a
//!   token is changed by deleting its file and restarting.
//! - **Never logged:** a [`Token`] prints as `Token(..)`, and a refusal of the file says what
//!   is wrong with it, never what it holds.

use super::folder;
use std::fmt;
use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::Path;
use tetera_ext_api::core::{Error, Result};

/// The token's folder in the data root: of its own, so that what may read it is the token's
/// alone.
pub const FOLDER: &str = "network";

/// The token's file in its folder.
pub const FILE: &str = "token.txt";

/// The bytes of a token the server makes: 128 bits, far past any guessing over the network,
/// and 32 hexadecimal digits, short enough to read and type once.
const BYTES: usize = 16;

/// The fewest characters a token written into the file may have.
pub const SHORTEST: usize = 16;

/// A token: the secret every caller gives. It never prints.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(..)")
    }
}

impl Token {
    /// A new token, from the system's random numbers: 32 lowercase hexadecimal digits.
    pub fn new() -> Result<Self> {
        let mut bytes = [0u8; BYTES];
        getrandom::fill(&mut bytes).map_err(|e| {
            Error::internal(format!(
                "the system gave no random numbers for a token: {e}"
            ))
        })?;
        Ok(Self(
            bytes.iter().map(|byte| format!("{byte:02x}")).collect(),
        ))
    }

    /// The token kept in `file`: its folder made if it isn't there and restricted, whether it
    /// was or not ([`folder::restrict`]); then the file read if it is there, and otherwise made
    /// with a new token. Refused, saying why, if the folder can't be restricted, and then no
    /// token is read or written; or if the file won't open or holds no token.
    pub fn kept_in(file: &Path) -> Result<Self> {
        let folder = file.parent().ok_or_else(|| {
            Error::internal(format!("the token's file {} has no folder", file.display()))
        })?;
        std::fs::create_dir_all(folder).map_err(|e| {
            Error::internal(format!(
                "the token's folder {} can't be made: {e}",
                folder.display()
            ))
        })?;
        folder::restrict(folder)?;
        match read(file)? {
            Some(token) => Ok(token),
            None => make(file),
        }
    }

    /// The token `text` holds, as its file has it: the token alone, the spaces and line ends
    /// around it aside, and a mark of UTF-8 before it, as Notepad may write. Refused, saying
    /// why but never what it holds, unless it is one that a header can carry, in RFC 6750's
    /// characters (letters, digits, `-`, `.`, `_`, `~`, `+` and `/`, with `=` only at its
    /// end), with [`SHORTEST`] characters or more.
    pub fn parse(text: &str) -> std::result::Result<Self, String> {
        let token = text.trim_start_matches('\u{feff}').trim();
        if token.is_empty() {
            return Err("it is empty".to_owned());
        }
        let body = token.trim_end_matches('=');
        let carried = |c: char| c.is_ascii_alphanumeric() || "-._~+/".contains(c);
        if body.is_empty() || !body.chars().all(carried) {
            return Err(
                "it holds more than a token: one line of letters, digits, and - . _ ~ + /, \
                 as a header carries one (RFC 6750)"
                    .to_owned(),
            );
        }
        if token.len() < SHORTEST {
            return Err(format!(
                "its token has {} characters, and a token needs {SHORTEST} or more",
                token.len()
            ));
        }
        Ok(Self(token.to_owned()))
    }

    /// The token itself, for the check, and for no log.
    pub fn secret(&self) -> &str {
        &self.0
    }
}

/// The token in `file`, if the file is there.
fn read(file: &Path) -> Result<Option<Token>> {
    match std::fs::read_to_string(file) {
        Ok(text) => Token::parse(&text).map(Some).map_err(|why| {
            Error::invalid_argument(format!(
                "the token's file {} won't do: {why}. Delete it, and the next start makes \
                 another",
                file.display()
            ))
        }),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Error::internal(format!(
            "the token's file {} won't open: {e}. The server reads it as the account it runs \
             as, which must be LocalSystem, an elevated administrator, or the file's owner",
            file.display()
        ))),
    }
}

/// A new token, written into `file`, which isn't there, in a folder restricted already: so
/// that the file is never readable by anyone else, even for a moment. If another start on the
/// same data root made the file meanwhile, its token is kept.
fn make(file: &Path) -> Result<Token> {
    let token = Token::new()?;
    let mut out = match OpenOptions::new().write(true).create_new(true).open(file) {
        Ok(out) => out,
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            return read(file)?.ok_or_else(|| {
                Error::internal(format!("the token's file {} went", file.display()))
            });
        }
        Err(e) => {
            return Err(Error::internal(format!(
                "the token's file {} can't be made: {e}",
                file.display()
            )));
        }
    };
    let written =
        (out.write_all(format!("{}\n", token.0).as_bytes())).and_then(|()| out.sync_all());
    if let Err(e) = written {
        drop(out);
        // Half a token is no token: the next start makes another.
        let _ = std::fs::remove_file(file);
        return Err(Error::internal(format!(
            "the token's file {} can't be written: {e}",
            file.display()
        )));
    }
    tracing::info!(
        file = %file.display(),
        "made the token for the lab's network: whoever opens the app is asked for it once, \
         and an administrator reads it in this file"
    );
    Ok(token)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_made_meanwhile_by_another_start_is_kept() {
        // As if another start on the same data root made the file between this one's read and
        // its make: the other's token is the one kept, and its file is left as it is.
        let folder =
            std::env::temp_dir().join(format!("tetera-network-meanwhile-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(FILE);
        std::fs::write(&file, "made-by-the-other-start\n").unwrap();
        let kept = make(&file);
        let text = std::fs::read_to_string(&file);
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(
            kept.unwrap().secret(),
            "made-by-the-other-start",
            "the other start's token"
        );
        assert_eq!(text.unwrap(), "made-by-the-other-start\n");
    }
}
