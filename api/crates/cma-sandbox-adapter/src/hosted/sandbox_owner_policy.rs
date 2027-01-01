#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("sandbox_owner_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SandboxOwnerIdentity<'a> {
    pub handle: &'a str,
    pub sandbox: &'a str,
    pub generation: u64,
    pub home: &'a str,
    pub boot: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures sandbox_owner_identity_rule(expected, observed, matches)))]
pub fn sandbox_owner_identity_matches(
    expected: SandboxOwnerIdentity<'_>,
    observed: SandboxOwnerIdentity<'_>,
) -> bool {
    expected.handle == observed.handle
        && expected.sandbox == observed.sandbox
        && expected.generation == observed.generation
        && expected.home == observed.home
        && expected.boot == observed.boot
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures sandbox_owner_scope_rule(expected, observed, matches)))]
pub fn sandbox_owner_scope_matches(expected: &str, observed: Option<&str>) -> bool {
    observed == Some(expected)
}
