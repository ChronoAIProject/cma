//! Plans and row dispositions for the retained command control snapshot.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Lookup<T> {
    Resources,
    Targeted {
        target: T,
        aliases: [&'static str; 2],
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Resource {
    Agent,
    Parent,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub struct IncompleteSnapshot;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_snapshot_lookups(target, result)))]
pub fn lookups<T>(target: Option<T>) -> Lookup<T> {
    match target {
        Some(target) => Lookup::Targeted {
            target,
            aliases: ["control", "response"],
        },
        None => Lookup::Resources,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_required_row(resource, observed, result)))]
pub fn required_row<T>(resource: Resource, observed: Option<(bool, T)>) -> Option<T> {
    match (resource, observed) {
        (Resource::Parent, Some((true, _))) | (_, None) => None,
        (_, Some((_, row))) => Some(row),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_command_row(observed, result)))]
pub fn command_row<T>(observed: Option<(bool, T)>) -> Result<Option<T>, IncompleteSnapshot> {
    match observed {
        Some((false, row)) => Ok(Some(row)),
        Some((true, _)) => Ok(None),
        None => Err(IncompleteSnapshot),
    }
}
