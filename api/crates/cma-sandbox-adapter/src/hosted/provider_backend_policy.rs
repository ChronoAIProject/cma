//! Decide which original provider candidate can be used after Create.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_backend_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CreatedRuntimeChoice { Created, Reconciled, Refuse }

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures created_runtime_choice_rule(created, observed, result)))]
pub fn created_runtime_choice(created: &str, observed: Option<&str>) -> CreatedRuntimeChoice {
    match observed {
        None => CreatedRuntimeChoice::Created,
        Some(value) if value == created => CreatedRuntimeChoice::Reconciled,
        Some(_) => CreatedRuntimeChoice::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_inventory_contains_rule(rows@, sandbox, result)))]
pub fn contains_provider_sandbox(rows: &[&str], sandbox: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant index <= rows@.len(), forall |i: int| 0 <= i < index ==> (#[trigger] rows@[i])@ != sandbox@, decreases rows@.len()-index))]
    while index < rows.len() {
        if rows[index] == sandbox { return true; }
        index += 1;
    }
    false
}
