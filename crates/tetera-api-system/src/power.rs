//! Power (P2.16, ADR-0032): restarting the service, and rebooting or shutting down the PC,
//! each confirmed in two steps, logged, and with a dry run. The `power` Thing joins with
//! P2.16 (docs/phases/m2.md); the configuration's `[power]` table is here first, so that the
//! server reads it, and gives it the host among its services.

use serde::Deserialize;

/// The server's configuration's `[power]` table: empty until P2.16, which adds the dry run
/// that makes every request one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PowerSettings {}
