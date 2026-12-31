#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("diagnostic_bindings_rules_spec.rs");

/// The observer may stage at most one page of candidate bindings per transaction.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures diagnostic_batch_allowed_rule(count, result)
))]
pub fn diagnostic_batch_allowed(count: usize) -> bool {
    count <= 200
}

/// Select the diagnostic write only when the key is absent from the active assignments.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures diagnostic_assignment_clear_rule(active@, key, result)
))]
pub fn diagnostic_assignment_clear(active: &[String], key: &String) -> bool {
    let mut position = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            position <= active.len(),
            forall |i: int| 0 <= i < position ==> (#[trigger] active@[i])@ != key@,
        decreases active.len() - position
    ))]
    while position < active.len() {
        if active[position] == *key {
            return false;
        }
        position += 1;
    }
    true
}

/// Project the revision's exact bit pattern into MongoDB's signed field.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures diagnostic_revision_rule(revision, result)
))]
pub fn diagnostic_revision(revision: u64) -> i64 {
    if revision <= i64::MAX as u64 {
        revision as i64
    } else {
        (revision as i128 - 18_446_744_073_709_551_616_i128) as i64
    }
}

/// Record the original checked-build overflow points and release-build bits.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DiagnosticExpiry {
    pub millis: i64,
    pub add_overflow: bool,
    pub multiply_overflow: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures diagnostic_expiry_rule(observed, result)
))]
pub fn diagnostic_expiry(observed: u64) -> DiagnosticExpiry {
    let unwrapped_seconds = observed as u128 + 86_400;
    let seconds = (unwrapped_seconds % 18_446_744_073_709_551_616_u128) as u64;
    let unwrapped_millis = seconds as u128 * 1000;
    let millis = (unwrapped_millis % 18_446_744_073_709_551_616_u128) as u64;
    DiagnosticExpiry {
        millis: diagnostic_revision(millis),
        add_overflow: unwrapped_seconds > u64::MAX as u128,
        multiply_overflow: unwrapped_millis > u64::MAX as u128,
    }
}
