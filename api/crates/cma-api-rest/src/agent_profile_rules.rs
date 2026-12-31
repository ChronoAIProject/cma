//! Admission and state projections used by Agent Profile REST routes.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_profile_rules_spec.rs");

/// Only the exact granted manage capability can reach the profile operation claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_manage_rule(observed, result)))]
pub fn profile_manage<E>(observed: Result<(), E>) -> bool {
    match observed {
        Ok(()) => true,
        Err(_) => false,
    }
}

/// Match the original prefix and exactly 32 lowercase hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_generated_id_rule(id@, prefix@, result)))]
pub fn profile_generated_id(id: &[u8], prefix: &[u8]) -> bool {
    if prefix.len() > id.len() || id.len() - prefix.len() != 32 {
        return false;
    }
    let beginning = &id[0..prefix.len()];
    let suffix = &id[prefix.len()..id.len()];
    let matching = crate::entity_tag_equal(beginning, prefix);
    let hex = crate::lower_hex_bytes(suffix, 32);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(beginning@ == id@.take(prefix.len() as int));
        assert(suffix@ == id@.subrange(prefix.len() as int, id.len() as int));
        assert(hex <==> forall|i: int| prefix.len() <= i < id.len() ==> {
            let byte = #[trigger] id@[i];
            48 <= byte <= 57 || 97 <= byte <= 102
        }) by {
            if hex {
                assert forall|i:int| prefix.len() <= i < id.len() implies {
                    let byte = #[trigger] id@[i];
                    48 <= byte <= 57 || 97 <= byte <= 102
                } by {
                    assert(id@[i] == suffix@[i - prefix.len()]);
                    assert(crate::request_rules::lowercase_hex_byte(suffix@[i - prefix.len()]));
                }
            } else if forall|i:int| prefix.len() <= i < id.len() ==> {
                let byte = #[trigger] id@[i];
                48 <= byte <= 57 || 97 <= byte <= 102
            } {
                assert forall|j:int| 0 <= j < suffix.len() implies
                    crate::request_rules::lowercase_hex_byte(#[trigger] suffix@[j]) by {
                    assert(suffix@[j] == id@[j + prefix.len()]);
                }
                assert(false);
            }
        }
    }
    matching && hex
}

/// The reserved identifier is an additional spelling only on the revision-read surface.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_revision_id_rule(id@, prefix@, reserved@, result)))]
pub fn profile_revision_id(id: &[u8], prefix: &[u8], reserved: &[u8]) -> bool {
    crate::entity_tag_equal(id, reserved) || profile_generated_id(id, prefix)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_profile_owned_rule(owner, caller, internal, result)))]
pub fn agent_profile_owned(owner: &str, caller: &str, internal: bool) -> bool {
    !internal && owner == caller
}

/// Internal profiles never disclose a revision, even to their owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_profile_revision_rule(owner, caller, uses_sandboxes, public, retired, internal, result)))]
pub fn agent_profile_revision(
    owner: &str,
    caller: &str,
    uses_sandboxes: bool,
    public: bool,
    retired: bool,
    internal: bool,
) -> bool {
    !internal && crate::revision_reader_allowed(owner, caller, uses_sandboxes, public, retired)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProfileLookupError<E> {
    Missing,
    Store(E),
}

/// Preserve the exact store error and distinguish a missing profile or revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_lookup_rule(observed, result)))]
pub fn profile_lookup<T, E>(observed: Result<Option<T>, E>) -> Result<T, ProfileLookupError<E>> {
    match observed {
        Ok(Some(value)) => Ok(value),
        Ok(None) => Err(ProfileLookupError::Missing),
        Err(error) => Err(ProfileLookupError::Store(error)),
    }
}

/// Return the first revision, or absence when the store returned an empty page.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_first_revision_rule(items@, result)))]
pub fn profile_first_revision<T>(mut items: Vec<T>) -> Option<T> {
    if items.is_empty() {
        None
    } else {
        Some(items.remove(0))
    }
}

/// Preserve the profile and the exact observed optional latest revision or its error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_view_parts_rule(profile, revision, result)))]
pub fn profile_view_parts<T, R, E>(
    profile: T,
    revision: Result<Option<R>, E>,
) -> Result<(T, Option<R>), E> {
    match revision {
        Ok(revision) => Ok((profile, revision)),
        Err(error) => Err(error),
    }
}

/// Increment the submitted draft version and retain each omitted metadata field.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_draft_rule(submitted_version, name, description, old_name, old_description, result)))]
pub fn profile_draft<T>(
    submitted_version: u64,
    name: Option<T>,
    description: Option<T>,
    old_name: T,
    old_description: T,
) -> Option<(u64, T, T)> {
    let Some(revision) = submitted_version.checked_add(1) else {
        return None;
    };
    let name = match name {
        Some(value) => value,
        None => old_name,
    };
    let description = match description {
        Some(value) => value,
        None => old_description,
    };
    Some((revision, name, description))
}

/// Decode success is the only admitted profile page query.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_query_rule(query, result)))]
pub fn profile_query<T, E>(query: Result<T, E>) -> Option<T> {
    match query {
        Ok(value) => Some(value),
        Err(_) => None,
    }
}
