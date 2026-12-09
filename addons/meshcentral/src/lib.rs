//! The MeshCentral add-on: MeshCentral's device groups become the name list of its system, which
//! agents pick customers' external references from, and the devices of the groups customers
//! cover become their assets.

pub mod check;
pub mod config;
pub mod conflicts;
pub mod details;
pub mod gate;
pub mod groups;
pub mod kinds;
pub mod meshcentral;
pub mod remote;
pub mod rights;
pub mod schedule;
pub mod serials;
pub mod sync;
pub mod system_info;
pub mod watch;

/// The name of its system the add-on gives the core, which agents read wherever it is named.
pub const DISPLAY_NAME: &str = "MeshCentral";
