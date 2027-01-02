//! Exact shapes accepted from pre-numbered Sandbox work records.

use crate::stored_value::rules::StoredValue;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const HISTORICAL_UNIT_STEPS: [&str; 19] = [
    "provision_runtime",
    "run_install",
    "mint_initial_credential",
    "deliver_initial_credential",
    "activate",
    "wait_for_credential_rotation",
    "mint_rotated_credential",
    "deliver_rotated_credential",
    "revoke_rotated_credential",
    "finish_credential_rotation",
    "run_lifecycle_operation",
    "stop_agents",
    "revoke_retirement_credentials",
    "teardown_runtime",
    "mark_retired",
    "retry_retired_revocations",
    "wait_for_purge",
    "purge",
    "none",
];

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures historical_lifecycle_rule(lifecycle, result)))]
pub fn has_historical_sandbox_lifecycle<T>(lifecycle: Option<&T>) -> bool {
    lifecycle.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures historical_step_shape(kind, fields, index, valid)))]
pub fn historical_step_is_valid(kind: &str, fields: usize, index: Option<i64>) -> bool {
    if kind == "create_profile_workspace" {
        return fields == 2
            && matches!(index, Some(number) if 0 <= number && number <= u16::MAX as i64);
    }
    if fields != 1 {
        return false;
    }
    let tags = HISTORICAL_UNIT_STEPS;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(tags@ =~= historical_unit_tags()); }
    let mut scanned = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant scanned <= tags.len(), tags@ =~= historical_unit_tags(),
            fields == 1, kind@ != "create_profile_workspace"@,
            forall |seen: int| 0 <= seen < scanned ==> #[trigger] tags@[seen]@ != kind@,
        decreases tags.len() - scanned
    ))]
    while scanned < tags.len() {
        if tags[scanned] == kind {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let selected = scanned as int;
                assert(historical_unit_tags()[selected]@ == kind@);
                assert(exists |found: int| 0 <= found < historical_unit_tags().len()
                    && historical_unit_tags()[found]@ == kind@);
            }
            return true;
        }
        scanned += 1;
    }
    false
}

// Rule — Only a Sandbox with a present, readable work document can strip a historical step. Absent work skips the strip and malformed work refuses.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures historical_work_document_result(observed, result)))]
pub fn historical_work_document<T>(
    observed: Option<StoredValue<T>>,
) -> Result<Option<T>, &'static str> {
    match observed {
        Some(StoredValue::Present(work)) => Ok(Some(work)),
        Some(StoredValue::Malformed) => Err("invalid historical sandbox work step"),
        Some(StoredValue::Absent) | None => Ok(None),
    }
}
