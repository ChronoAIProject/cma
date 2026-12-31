use crate::rules::{retained_binding_exact, RuntimeBindingEvidence};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_authority_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AuthorityField<'a> {
    Absent,
    Present,
    Count(usize),
    Flag(bool),
    Number(u64),
    Signed(i32),
    Text(&'a str),
}

/// Compare both complete ordered authority projections, including option and collection boundaries.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_authority_fields_rule(left, right, result)))]
pub fn runtime_authority_fields_match(
    left: &[AuthorityField<'_>],
    right: &[AuthorityField<'_>],
) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= left.len(),
            left.len() == right.len(),
            forall|i: int| 0 <= i < index ==> authority_field_eq(#[trigger] left@[i], right@[i]),
        decreases left.len() - index,
    ))]
    while index < left.len() {
        use AuthorityField::*;
        let equal = match (&left[index], &right[index]) {
            (Absent, Absent) | (Present, Present) => true,
            (Count(a), Count(b)) => a == b,
            (Flag(a), Flag(b)) => a == b,
            (Number(a), Number(b)) => a == b,
            (Signed(a), Signed(b)) => a == b,
            (Text(a), Text(b)) => *a == *b,
            _ => false,
        };
        if !equal {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RuntimeAuthority<'a> {
    pub status: &'a str,
    pub owner: &'a str,
    pub runtime: Option<RuntimeBindingEvidence<'a>>,
    pub home: &'a [AuthorityField<'a>],
    pub high_water: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StartupBindingAuthority<'a> {
    pub runtime: Option<RuntimeBindingEvidence<'a>>,
    pub suspended: Option<RuntimeBindingEvidence<'a>>,
    pub home: &'a [AuthorityField<'a>],
}

// Rule — Startup refresh requires the exact stored current binding, suspended binding and retained Home.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures startup_binding_authority_rule(original, observed, same)))]
pub fn startup_binding_authority_matches(
    original: StartupBindingAuthority<'_>,
    observed: StartupBindingAuthority<'_>,
) -> bool {
    retained_binding_exact(original.runtime, observed.runtime)
        && retained_binding_exact(original.suspended, observed.suspended)
        && runtime_authority_fields_match(original.home, observed.home)
}

/// Revalidate both active records, including all durable runtime and Home authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_hydration_authority_rule(current, expected, result)))]
pub fn exact_hydration_authority(
    current: RuntimeAuthority<'_>,
    expected: RuntimeAuthority<'_>,
) -> bool {
    current.status == "active"
        && expected.status == "active"
        && current.owner == expected.owner
        && retained_binding_exact(current.runtime, expected.runtime)
        && runtime_authority_fields_match(current.home, expected.home)
        && current.high_water == expected.high_water
}

/// Reserved recovery cannot change the rendered provider request or admit a different update target.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_reserved_recovery_rule(current, original, target, retained, result)))]
pub fn exact_reserved_recovery(
    current: &[AuthorityField<'_>],
    original: &[AuthorityField<'_>],
    target: Option<&str>,
    retained: &str,
) -> bool {
    runtime_authority_fields_match(current, original)
        && crate::rules::reserved_recovery_image_matches(target, retained)
}
