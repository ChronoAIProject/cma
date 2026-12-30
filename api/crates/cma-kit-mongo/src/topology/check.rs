#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("check_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const SNAPSHOT_READ_MIN_WIRE_VERSION: i64 = 13;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TopologyRefusal {
    Standalone,
    MissingMaxWireVersion,
    UnsupportedMaxWireVersion(i64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transaction_server_supported(has_set_name, msg, max_wire_version, result)))]
pub fn check_transaction_server(
    has_set_name: bool,
    msg: Option<&str>,
    max_wire_version: Option<i64>,
) -> Result<(), TopologyRefusal> {
    let is_mongos = match msg {
        Some(message) => message == "isdbgrid",
        None => false,
    };
    if !has_set_name && !is_mongos {
        return Err(TopologyRefusal::Standalone);
    }
    let Some(version) = max_wire_version else {
        return Err(TopologyRefusal::MissingMaxWireVersion);
    };
    if version < SNAPSHOT_READ_MIN_WIRE_VERSION {
        return Err(TopologyRefusal::UnsupportedMaxWireVersion(version));
    }
    Ok(())
}
