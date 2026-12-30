#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("aborted_cleanup_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CheckpointUid<'a> {
    Conflict,
    Keep,
    Record(&'a str),
}

/// An absent checkpoint records the observation. A retained checkpoint accepts only its own UID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_uid_rule(retained, observed, result)))]
pub fn checkpoint_uid<'a>(retained: Option<&str>, observed: &'a str) -> CheckpointUid<'a> {
    match retained {
        Some(existing) if existing != observed => CheckpointUid::Conflict,
        Some(_) => CheckpointUid::Keep,
        None => CheckpointUid::Record(observed),
    }
}

/// Select the first nonempty owner UID for the exact API version, kind and name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_reference_uid_rule(owners@, api_version, kind, name, result)))]
pub fn owner_reference_uid<'a>(
    owners: &[(&str, &str, &str, &'a str)],
    api_version: &str,
    kind: &str,
    name: &str,
) -> Option<&'a str> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= owners.len(),
            forall |i: int| 0 <= i < index ==> !owner_reference_matches(#[trigger] owners@[i], api_version, kind, name),
        decreases owners.len() - index,
    ))]
    while index < owners.len() {
        let (version, resource, owner_name, uid) = owners[index];
        if version == api_version && resource == kind && owner_name == name && !uid.is_empty() {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(owner_reference_matches(owners@[index as int], api_version, kind, name));
                assert forall |i: int| 0 <= i < owners@.len()
                    && owner_reference_matches(#[trigger] owners@[i], api_version, kind, name)
                    && (forall |j: int| 0 <= j < i ==> !owner_reference_matches(#[trigger] owners@[j], api_version, kind, name))
                    implies i == index by {
                    if i < index {
                        assert(!owner_reference_matches(owners@[i], api_version, kind, name));
                    } else if index < i {
                        assert(!owner_reference_matches(owners@[index as int], api_version, kind, name));
                    }
                }
            }
            return Some(uid);
        }
        index += 1;
    }
    None
}
