//! Retained identity checks for legacy warm-pool Home adoption.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("legacy_home_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LegacyHomeMember<'a> {
    pub name: &'a str,
    pub namespace: Option<&'a str>,
    pub uid: Option<&'a str>,
    pub version: Option<&'a str>,
    pub deleting: bool,
    pub owners: &'a [(&'a str, &'a str, &'a str, &'a str, Option<bool>)],
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_home_member_rule(member, expected, authority, result)))]
pub fn legacy_home_member_matches(
    member: &LegacyHomeMember<'_>,
    expected: (&str, &str),
    authority: (&str, &str, &str),
) -> bool {
    member.name == expected.0
        && matches!(member.namespace, Some(namespace) if namespace == expected.1)
        && !member.deleting
        && matches!(member.uid, Some(uid) if !uid.is_empty())
        && matches!(member.version, Some(version) if !version.is_empty())
        && member.owners.len() == 1
        && {
            let (api, kind, name, uid, controller) = member.owners[0];
            api == authority.0 && kind == "SandboxClaim"
                && name == authority.1 && uid == authority.2
                && controller == Some(true)
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_home_pvc_lineage_rule(observed, expected, result)))]
pub fn legacy_home_pvc_lineage_matches(
    observed: (Option<&str>, Option<&str>),
    expected: (&str, &str),
) -> bool {
    matches!(observed.0, Some(seed) if seed == expected.0)
        && matches!(observed.1, Some(pool) if pool == expected.1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_home_owned_pvc_rule(owner_valid, allocation_recorded, marked_managed, result)))]
pub fn legacy_home_owned_pvc_allowed(
    owner_valid: bool,
    allocation_recorded: bool,
    marked_managed: bool,
) -> bool {
    owner_valid && !allocation_recorded && !marked_managed
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_home_template_edits_rule(init, probe, result)))]
pub fn legacy_home_template_edits(init: (bool, bool), probe: (bool, bool)) -> (bool, bool) {
    (init.0 && init.1, !probe.0 && probe.1)
}
