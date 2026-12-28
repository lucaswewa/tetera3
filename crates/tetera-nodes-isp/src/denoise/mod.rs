//! Denoising (P3.07): the nodes `tetera.isp.temporal-mean`, over the last frames, and
//! `tetera.isp.bilateral`, each one the live view can run, chosen as its node is (ADR-0034),
//! so that neither runs unless chosen. Empty until P3.07.

use crate::Isp;
use std::sync::Arc;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;

/// Registers this module's nodes: none until P3.07.
pub fn register(_r: &mut Registrar, _isp: &Arc<Isp>) -> Result<()> {
    Ok(())
}
