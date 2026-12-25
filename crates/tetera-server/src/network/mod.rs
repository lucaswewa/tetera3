//! Where the server listens, and who may call it (P2.21, ADR-0033): the configuration's
//! `[network]`, and the token every caller gives on the lab's network, with teta-wot's bearer
//! authentication (plan Q4).
//!
//! A skeleton until P2.21 (docs/phases/m2.md): the server listens on loopback alone, as in
//! M1, and anyone who reaches it may call. The server makes a [`Network`] as it starts, for
//! the address it binds ([`crate::listen`]) and for its Things' security
//! ([`crate::assembly::server`]), so that P2.21 changes neither.

use crate::config::Folders;
use serde::Deserialize;
use std::net::{Ipv4Addr, SocketAddr};
use teta_wot::server::ThingServerBuilder;
use tetera_ext_api::core::Result;

/// The configuration's `[network]` table: empty until P2.21, which adds the address to
/// listen on and the token.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {}

/// Where the server listens, and who may call it, as the configuration says: made once as
/// it starts.
#[derive(Debug, Clone, Default)]
pub struct Network {}

impl Network {
    /// The network `settings` describe, for a server whose files are in `folders`, where
    /// P2.21 keeps the token.
    pub fn new(_settings: &Settings, _folders: &Folders) -> Result<Self> {
        Ok(Self {})
    }

    /// The address to listen on, at `port`: this PC's loopback alone until P2.21 (plan Q4).
    pub fn address(&self, port: u16) -> SocketAddr {
        SocketAddr::from((Ipv4Addr::LOCALHOST, port))
    }

    /// `builder`, its Things and the API crates' routes added, with who may call them: anyone
    /// who reaches the server until P2.21. The app's routes are merged after this, at the
    /// root, and stay public, as do the docs and the Thing Descriptions.
    pub fn secure(&self, builder: ThingServerBuilder) -> ThingServerBuilder {
        builder
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn until_p2_21_it_listens_on_loopback_alone() {
        let folders = Folders::in_root(Path::new(r"D:\data"));
        let network = Network::new(&Settings::default(), &folders).unwrap();
        assert_eq!(network.address(5000), "127.0.0.1:5000".parse().unwrap());
        assert_eq!(network.address(0).port(), 0);
    }
}
