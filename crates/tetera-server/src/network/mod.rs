//! Where the server listens, and who may call it (P2.21, ADR-0033): the configuration's
//! `[network]`, and the token every caller gives once the server is on the lab's network,
//! checked by teta-wot's bearer authentication (plan Q4).
//!
//! ```toml
//! [network]
//! address = "0.0.0.0"   # every IPv4 network the PC is on; the default is 127.0.0.1
//! token = true          # every caller gives the token: always beyond loopback
//! ```
//!
//! - **Where it listens:** this PC's loopback, `127.0.0.1`, unless `address` names another:
//!   `0.0.0.0` for every IPv4 network the PC is on, `::` for every IPv6 one, or one of its
//!   own addresses. The port is `[server] port`'s, or the command line's.
//! - **Who may call:** on loopback, anyone who reaches the server, as in M1, unless `token =
//!   true` asks for the token there too. Beyond loopback, every caller gives the token,
//!   wherever the call comes from, the PC's own loopback included; `token = false` there is
//!   refused.
//! - **The token** is kept in `network\token.txt` in the data root ([`token_file`]): made from
//!   the system's random numbers on the first start that needs one, and read on every start
//!   after, so that a browser given it once goes on working. A file deleted is made again,
//!   with a new token, at the next start that needs one ([`Token`]). Its folder is restricted
//!   to LocalSystem, the administrators and its owner on every start, before the token is read
//!   or written; if it can't be, the server keeps no token there, and doesn't start.
//! - **What it guards:** every Thing's affordance and every route the API crates merge, all
//!   under `/api/v1`, as `Authorization: Bearer <token>`. A WebSocket, to which a browser
//!   can't give a header, gives it as its first message, `{"authorization": "Bearer
//!   <token>"}`, as teta-wot's do. A call without it, or with a wrong one, is answered `401`,
//!   with `WWW-Authenticate: Bearer`; a socket is closed with 1008.
//! - **What stays public:** the Thing Descriptions, discovery, the OpenAPI document and the
//!   docs, as teta-wot keeps them, each describing the token, so that a client can learn what
//!   to send; and the app's files, its page and its assets ([`crate::web`]), so that a browser
//!   loads the app that then asks for the token.
//!
//! The server makes a [`Network`] twice as it starts, for the address it binds
//! ([`crate::listen`]) and for its Things' security ([`crate::assembly::server`]): the first
//! makes the token's file, if it must, and the second reads it, so both have the same token.

mod bearer;
mod folder;
mod token;

pub use bearer::is_the_apps;
pub use token::{FILE, FOLDER, SHORTEST, Token};

use crate::config::Folders;
use bearer::Bearer;
use serde::Deserialize;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use teta_wot::server::{Security, ThingServerBuilder};
use tetera_ext_api::core::{Error, Result};

/// The address the server listens on unless the configuration names another: this PC's
/// loopback.
pub const LOOPBACK: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

/// The configuration's `[network]` table: where the server listens, and whether every
/// caller gives the token. Read from the file's words, and refused, saying why, if they would
/// put the server on the lab's network without the token or name no address.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "Written")]
pub struct Settings {
    /// The address to listen on: this PC's loopback, [`LOOPBACK`], unless the configuration
    /// names another.
    pub address: IpAddr,
    /// Whether every caller gives the token: beyond loopback always, and on loopback if the
    /// configuration asks.
    pub token: bool,
}

impl Default for Settings {
    /// Loopback, and no token: M1's.
    fn default() -> Self {
        Self {
            address: LOOPBACK,
            token: false,
        }
    }
}

impl Settings {
    /// On `address`, with the token beyond loopback and not on it, as a file naming the address
    /// alone has it.
    pub fn on(address: IpAddr) -> Self {
        Self {
            address,
            token: !on_loopback(address),
        }
    }

    /// The same, every caller giving the token, on loopback too.
    pub fn with_token(self) -> Self {
        Self {
            token: true,
            ..self
        }
    }
}

/// `[network]` as the file writes it: each key it may name, and nothing else.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Written {
    /// The address, as written.
    address: Option<String>,
    /// Whether every caller gives the token, if the file says.
    token: Option<bool>,
}

impl TryFrom<Written> for Settings {
    type Error = String;

    fn try_from(written: Written) -> std::result::Result<Self, String> {
        let address = match written.address {
            None => LOOPBACK,
            Some(text) => text.trim().parse().map_err(|_| {
                format!(
                    "the address `{text}` isn't an IP address: 127.0.0.1 for this PC alone, \
                     0.0.0.0 for every IPv4 network it is on, or one of its own addresses"
                )
            })?,
        };
        let settings = match written.token {
            Some(token) => Self { address, token },
            None => Self::on(address),
        };
        match refusal(&settings) {
            Some(why) => Err(why),
            None => Ok(settings),
        }
    }
}

/// Whether `address` is this PC's loopback alone, which no other machine reaches: an IPv4
/// address in 127.0.0.0/8, `::1`, or either as IPv6 writes an IPv4 address.
pub fn on_loopback(address: IpAddr) -> bool {
    address.to_canonical().is_loopback()
}

/// Why `settings` won't do, if they won't: a server on the lab's network asks every caller
/// for the token.
fn refusal(settings: &Settings) -> Option<String> {
    (!settings.token && !on_loopback(settings.address)).then(|| {
        format!(
            "on {}, the server would be on the lab's network, where every caller gives the \
             token: `token = false` is for loopback alone",
            settings.address
        )
    })
}

/// The token's file in the data root whose folders are `folders`: `network\token.txt`.
pub fn token_file(folders: &Folders) -> PathBuf {
    folders.root.join(FOLDER).join(FILE)
}

/// Where the server listens, and who may call it, as the configuration says: made as it
/// starts. By default, M1's: loopback, and anyone may call.
#[derive(Debug, Clone)]
pub struct Network {
    /// The address it listens on.
    address: IpAddr,
    /// The token every caller gives, and its file, if it asks for one.
    token: Option<(Token, PathBuf)>,
}

impl Default for Network {
    fn default() -> Self {
        Self {
            address: LOOPBACK,
            token: None,
        }
    }
}

impl Network {
    /// The network `settings` describe, for a server whose files are in `folders`: its token,
    /// if it asks for one, read from its file in the data root ([`token_file`]), or made there
    /// if the file isn't there yet, its folder restricted first. Refused, saying why, if the
    /// settings would put it on the lab's network without the token, the folder can't be
    /// restricted, or the file won't do.
    pub fn new(settings: &Settings, folders: &Folders) -> Result<Self> {
        if let Some(why) = refusal(settings) {
            return Err(Error::invalid_argument(why));
        }
        let token = if settings.token {
            let file = token_file(folders);
            Some((Token::kept_in(&file)?, file))
        } else {
            None
        };
        Ok(Self {
            address: settings.address,
            token,
        })
    }

    /// The address to listen on, at `port`.
    pub fn address(&self, port: u16) -> SocketAddr {
        SocketAddr::new(self.address, port)
    }

    /// Whether every caller gives the token.
    pub fn asks_for_token(&self) -> bool {
        self.token.is_some()
    }

    /// `builder`, its Things and the API crates' routes added, with who may call them: if
    /// the network asks for the token, whoever gives it, through teta-wot's bearer
    /// authentication, and otherwise anyone who reaches the server. The app's routes, merged
    /// after this at the root, stay public, as do the docs and the Thing Descriptions.
    ///
    /// teta-wot's bearer [`Security`](teta_wot::server::Security) is set as well as the
    /// authenticator that checks it, as teta-wot's OpenAPI document describes the one and not
    /// the other: so `/openapi.json` describes the token too, and its pages offer to give it.
    /// teta-wot checks every call with the authenticator alone once one is set.
    pub fn secure(&self, builder: ThingServerBuilder) -> ThingServerBuilder {
        match &self.token {
            Some((token, file)) => {
                tracing::info!(
                    file = %file.display(),
                    "every call to the API gives the token, kept in its file"
                );
                (builder.security(Security::bearer(token.secret())))
                    .authenticator(Bearer::new(token))
            }
            None => builder,
        }
    }
}

#[cfg(test)]
mod tests;
