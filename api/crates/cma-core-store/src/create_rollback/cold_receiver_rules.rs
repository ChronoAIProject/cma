//! Decide which stored Create row may receive the native credential.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("cold_receiver_rules_spec.rs");

/// Whether a Create row names a qualified receiver.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiverVerdict {
    Qualified,
    Absent,
    /// The detached authority on the row disagrees with its allocation.
    Contradicted,
}

/// Rule — A row without the exact allocation marker is no receiver. It is a contradiction when it holds a detached authority.
#[cfg_attr(verus_keep_ghost, verus_spec(verdict => ensures receiver_marker_rule(detached, marker_matches, verdict)))]
pub fn receiver_marker(detached: bool, marker_matches: bool) -> ReceiverVerdict {
    if marker_matches {
        ReceiverVerdict::Qualified
    } else {
        unqualified(detached)
    }
}

/// Rule — Missing proof is a contradiction only for a detached authority.
#[cfg_attr(verus_keep_ghost, verus_spec(verdict => ensures unqualified_receiver_rule(detached, verdict)))]
pub fn unqualified(detached: bool) -> ReceiverVerdict {
    if detached {
        ReceiverVerdict::Contradicted
    } else {
        ReceiverVerdict::Absent
    }
}

/// The names of one native claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct ReceiverClaim<'a> {
    pub uid: &'a str,
    pub name: &'a str,
    pub sandbox_name: Option<&'a str>,
    pub runtime_generation: u64,
}

/// The pool claim that an attached Home still holds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct ReceiverPool<'a> {
    pub cleaned: bool,
    pub cleanup_recorded: bool,
    pub claim: Option<ReceiverClaim<'a>>,
    /// The complete claim request equals the request of the origin.
    pub request_matches: bool,
}

/// The bound Home and runtime of one decoded Create row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct ReceiverBinding<'a> {
    pub provision_generation: Option<u64>,
    pub boot_is_valid: bool,
    pub home_is_valid: bool,
    pub origin: Option<ReceiverClaim<'a>>,
    pub pool: Option<ReceiverPool<'a>>,
}

/// Rule — The attached pool claim is the origin claim and no cleanup has begun.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures receiver_pool_rule(pool, origin, generation, matches)))]
pub fn receiver_pool_matches(
    pool: Option<ReceiverPool<'_>>,
    origin: ReceiverClaim<'_>,
    generation: u64,
) -> bool {
    let Some(pool) = pool else {
        return false;
    };
    let Some(claim) = pool.claim else {
        return false;
    };
    !pool.cleaned
        && !pool.cleanup_recorded
        && pool.request_matches
        && claim.runtime_generation == generation
        && claim.uid == origin.uid
        && claim.name == origin.name
        && match (claim.sandbox_name, origin.sandbox_name) {
            (Some(held), Some(original)) => held == original,
            (None, None) => true,
            _ => false,
        }
}

/// Rule — A receiver has an unreleased Home with its receipt and runtime, a native origin and the generation of this Create. A detached authority must also match the original allocation. An attached Home must still hold its claim.
#[cfg_attr(verus_keep_ghost, verus_spec(verdict => ensures cold_receiver_rule(detached, binding, generation, verdict)))]
pub fn cold_receiver(
    detached: bool,
    binding: Option<ReceiverBinding<'_>>,
    generation: u64,
) -> ReceiverVerdict {
    // Without a bound Home there is nothing to contradict yet.
    let Some(binding) = binding else {
        return ReceiverVerdict::Absent;
    };
    let Some(origin) = binding.origin else {
        return unqualified(detached);
    };
    let same_generation = match binding.provision_generation {
        Some(bound) => bound == generation,
        None => false,
    };
    if !same_generation || !binding.boot_is_valid || !binding.home_is_valid {
        return unqualified(detached);
    }
    let matches = if detached {
        origin.runtime_generation == generation
    } else {
        receiver_pool_matches(binding.pool, origin, generation)
    };
    if matches {
        ReceiverVerdict::Qualified
    } else {
        unqualified(detached)
    }
}

/// How a rollback reads the Home dispatch marker of its Create.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeDispatchRead {
    Missing,
    /// The marker is a document. The flags say whether the row still holds its
    /// Home and whether the marker is one of the two accepted forms.
    Marker {
        has_home: bool,
        matches: bool,
    },
    Other,
}

/// Rule — A missing marker means that no Home request was sent. A stored marker must belong to the exact Home.
#[cfg_attr(verus_keep_ghost, verus_spec(sent => ensures home_dispatch_rule(read, sent)))]
pub fn home_was_dispatched(read: HomeDispatchRead) -> Result<bool, ()> {
    match read {
        HomeDispatchRead::Missing => Ok(false),
        HomeDispatchRead::Marker {
            has_home: true,
            matches: true,
        } => Ok(true),
        _ => Err(()),
    }
}
