//! Decide which Agents one search for due work reads.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The startups that a search reads: every one, all without some Sandboxes, or those of one Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupReach {
    Every,
    Without,
    One,
}

/// Who reads the due work. `R` reads among the Agents of this instance.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiscoveryReader<R> {
    /// Search all Agents.
    Every,
    Owned(R),
    /// Search the owned Agents, and give up after a fixed time.
    OwnedInTime(R),
}

// Rule — Only a search that leaves out no startup and no cooling Agent may use and renew what is known about an empty collection.
#[cfg_attr(verus_keep_ghost, verus_spec(unrestricted => ensures due_search_rule(startups, cooldowns, unrestricted)))]
pub fn search_unrestricted(startups: StartupReach, cooldowns: bool) -> bool {
    matches!(startups, StartupReach::Every) && !cooldowns
}

// Rule — Only a search that leaves nothing out ends without a read, and only when the collection is known to be empty.
#[cfg_attr(verus_keep_ghost, verus_spec(ends => ensures due_search_empty_rule(startups, cooldowns, known_empty, ends)))]
pub fn search_is_empty(startups: StartupReach, cooldowns: bool, known_empty: bool) -> bool {
    search_unrestricted(startups, cooldowns) && known_empty
}

// Rule — An instance that owns Agents searches only among them, and in a fixed time while retry hints are active.
#[cfg_attr(verus_keep_ghost, verus_spec(reader => ensures due_reader_rule(owned, hints_active, reader)))]
pub fn discovery_reader<R>(owned: Option<R>, hints_active: bool) -> DiscoveryReader<R> {
    match owned {
        None => DiscoveryReader::Every,
        Some(read) => {
            if hints_active {
                DiscoveryReader::OwnedInTime(read)
            } else {
                DiscoveryReader::Owned(read)
            }
        }
    }
}
