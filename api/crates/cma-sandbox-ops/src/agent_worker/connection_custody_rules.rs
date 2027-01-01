#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("connection_custody_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConnectionCustody<Deadline> {
    Skip,
    Foreign(Deadline),
    ReadPark,
    Parked,
    Acquire,
}

/// Rule — Preserve local skip before a foreign owner, and observe the original
/// inspection park only when neither earlier disposition applies.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures connection_custody_rule(skip, foreign, park, route)))]
pub fn connection_custody_route<Deadline>(
    skip: bool,
    foreign: Option<Deadline>,
    park: Option<bool>,
) -> ConnectionCustody<Deadline> {
    if skip {
        return ConnectionCustody::Skip;
    }
    if let Some(deadline) = foreign {
        return ConnectionCustody::Foreign(deadline);
    }
    match park {
        None => ConnectionCustody::ReadPark,
        Some(true) => ConnectionCustody::Parked,
        Some(false) => ConnectionCustody::Acquire,
    }
}
