//! Validate the entire requested skill sequence and its original versions.

use crate::lifecycle_service_selection_rules::lifecycle_text_id;
use crate::lifecycle_validation_rules::lifecycle_identifier;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_request_identity_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LifecycleSkillRequest<'a> {
    pub id: &'a str,
    pub version: Option<&'a str>,
}

// Rule — Return the exact full list only when every originally requested skill has a valid ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_skill_roster_rule(skills, result)))]
pub fn lifecycle_skill_roster<'a, 'b>(
    skills: &'a [LifecycleSkillRequest<'b>],
) -> Option<&'a [LifecycleSkillRequest<'b>]> {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        i <= skills.len(),
        forall|j: int| 0 <= j < i ==> lifecycle_skill_entry_valid(#[trigger] skills@[j]),
        decreases skills.len() - i,
    ))]
    while i < skills.len() {
        if !lifecycle_text_id(skills[i].id, false) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let j = i as int;
                assert(!lifecycle_skill_entry_valid(skills@[j]));
                assert(!(forall|k: int| 0 <= k < skills@.len()
                    ==> lifecycle_skill_entry_valid(#[trigger] skills@[k]))) by {
                    if forall|k: int| 0 <= k < skills@.len()
                        ==> lifecycle_skill_entry_valid(#[trigger] skills@[k])
                    {
                        assert(lifecycle_skill_entry_valid(skills@[j]));
                    }
                };
            }
            return None;
        }
        i += 1;
    }
    Some(skills)
}

// Rule — An absent Image Manager identifier is allowed, but a supplied ID must be nonblank and no more than 256 UTF-8 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_image_request_id_rule(image, result)))]
pub fn lifecycle_image_request_id(image: Option<&str>) -> bool {
    match image {
        Some(id) => lifecycle_text_id(id, false),
        None => true,
    }
}

// Rule — An absent GitHub connection is allowed, while a supplied identifier has the original 128-byte ASCII grammar.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_connection_request_id_rule(connection, result)))]
pub fn lifecycle_connection_request_id(connection: Option<&[u8]>) -> bool {
    match connection {
        Some(id) => lifecycle_identifier(id, 128),
        None => true,
    }
}
