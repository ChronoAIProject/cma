//! Sandbox Profile availability and draft updates.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_profile_rules_spec.rs");

/// Creation supplies the default policy, while an edit supplies the retained policy.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_availability_rule(requested, fallback, result)))]
pub fn sandbox_availability<A>(requested: Option<A>, fallback: A) -> A {
    match requested {
        Some(value) => value,
        None => fallback,
    }
}

/// Return the exact next version, edited metadata and live availability policy.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_draft_rule(submitted, name, description, old_name, old_description, requested_availability, old_availability, result)))]
pub fn sandbox_draft<T, A>(
    submitted: u64,
    name: Option<T>,
    description: Option<T>,
    old_name: T,
    old_description: T,
    requested_availability: Option<A>,
    old_availability: A,
) -> Option<(u64, T, T, A)> {
    let (version, name, description) = crate::agent_profile_rules::profile_draft(
        submitted,
        name,
        description,
        old_name,
        old_description,
    )?;
    let availability = sandbox_availability(requested_availability, old_availability);
    Some((version, name, description, availability))
}
