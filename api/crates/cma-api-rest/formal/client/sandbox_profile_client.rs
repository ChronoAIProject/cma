use cma_api_rest::sandbox_profile_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_sandbox_availability(requested: Option<(bool,u8,bool)>, retained: (bool,u8,bool)) {
    let result = sandbox_availability(requested, retained);
    assert(requested.is_none() ==> result == retained); // checks sandbox_availability_rule with sandbox_profile_client::check_sandbox_availability in sandbox_profile::sandbox_profile_availability_preserves_all_policy_fields
    assert(requested.is_some() ==> result == requested.unwrap());
    let defaults = sandbox_availability(None, (false, 1u8, false));
    let explicit = sandbox_availability(Some((true, 5u8, true)), (false, 1u8, false));
    assert(defaults == (false, 1, false) && explicit == (true, 5, true));
}

pub fn check_sandbox_draft(
    version: u64, name: Option<u8>, description: Option<u8>, old_name: u8, old_description: u8,
    requested: Option<(bool,u8,bool)>, retained: (bool,u8,bool),
) {
    let result = sandbox_draft(version, name, description, old_name, old_description, requested, retained);
    assert(result.is_some() && requested.is_none() ==> result.unwrap().3 == retained); // checks sandbox_draft_rule with sandbox_profile_client::check_sandbox_draft in sandbox_profile::sandbox_profile_drafts_keep_version_metadata_and_availability
    assert(result.is_some() && requested.is_some() ==> result.unwrap().3 == requested.unwrap());
    assert(result.is_some() <==> version < u64::MAX);
    assert(result.is_some() ==> result.unwrap().0 as int == version as int + 1);
    assert(result.is_some() && name.is_some() ==> result.unwrap().1 == name.unwrap());
    assert(result.is_some() && name.is_none() ==> result.unwrap().1 == old_name);
    assert(result.is_some() && description.is_some() ==> result.unwrap().2 == description.unwrap());
    assert(result.is_some() && description.is_none() ==> result.unwrap().2 == old_description);
    let edit = sandbox_draft(1, Some(8u8), None, 4, 9, None, (true, 3u8, false));
    let overflow = sandbox_draft(u64::MAX, None, None, 4u8, 9, Some((true, 5u8, true)), (false, 1, false));
    assert(edit == Some((2,8,9,(true,3,false))) && overflow.is_none());
}

}
