//! Decide the initial title pair from the existing title and preference checks.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_creation_title_spec.rs");

/// A clean name needs no preference. Only a user-named Agent can start with
/// an exact override, and only when cleanup changed the name.
// Rule — At revision zero keep a valid clean title alone or pair its nonempty cleanup with the exact owner name for manual and lifecycle Agents.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures creation_title_rule(name, cleaned, valid, owner_named, revision, result)
))]
pub fn creation_title<'a>(
    name: &'a str,
    cleaned: Option<&'a str>,
    valid: bool,
    owner_named: bool,
    revision: u64,
) -> Option<(&'a str, Option<&'a str>)> {
    let Some(title) = cleaned else {
        return None;
    };
    if !valid || name.is_empty() || title.is_empty() || revision != 0 {
        return None;
    }
    if title == name {
        Some((title, None))
    } else if owner_named {
        Some((title, Some(name)))
    } else {
        None
    }
}
