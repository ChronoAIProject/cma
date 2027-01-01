use crate::archive_source::private_file_policy::archive_evidence_matches;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("configuration_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(absolute => ensures custody_absolute_path_rule(components@, absolute)))]
pub fn custody_path_is_absolute(components: &[&[u8]]) -> bool {
    let rooted = !components.is_empty() && components[0].len() == 1 && components[0][0] == b'/';
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        if rooted {
            assert(components@[0]@ =~= seq![b'/']);
        }
    }
    rooted
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures custody_same_path_rule(left@, right@, same)))]
pub fn custody_paths_match(left: &[&[u8]], right: &[&[u8]]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            left.len() == right.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] left@[i])@ == right@[i]@,
    ))]
    for index in 0..left.len() {
        if !archive_evidence_matches(left[index], right[index]) {
            return false;
        }
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures custody_config_paths_rule(write_path, verify_path, allowed)))]
pub fn custody_config_paths_allowed(write_path: Option<&[&[u8]]>, verify_path: &[&[u8]]) -> bool {
    match write_path {
        Some(write_path) => {
            custody_path_is_absolute(write_path)
                && custody_path_is_absolute(verify_path)
                && !custody_paths_match(write_path, verify_path)
        }
        None => custody_path_is_absolute(verify_path),
    }
}
