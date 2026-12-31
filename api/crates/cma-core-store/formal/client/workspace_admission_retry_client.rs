use cma_core_store::workspace_admission_retry::rules::*;
use vstd::prelude::*;

verus! {
    pub fn retry_starts_after_attempt_zero_and_caps_at_32() {
        let first = admission_retry_delay(0);
        let second = admission_retry_delay(1);
        let before_cap = admission_retry_delay(5);
        let cap = admission_retry_delay(6);
        let ceiling = admission_retry_delay(usize::MAX);
        assert(first is None && second == Some(1u64) && before_cap == Some(16u64) && cap == Some(32u64) && ceiling == Some(32u64)); // checks admission_retry_delay_rule as workspace-admission-retry-delay with workspace_admission_retry_client::retry_starts_after_attempt_zero_and_caps_at_32 in workspace_admission_retry::admission_retry_delay_has_the_original_cap
    }

    pub fn retry_detail_distinguishes_empty_and_absent() {
        let empty = admission_retry_detail(Some(""));
        let absent = admission_retry_detail(None);
        assert(empty@ == ""@ && absent@ == "no driver result"@); // checks admission_retry_detail_rule as workspace-admission-retry-detail with workspace_admission_retry_client::retry_detail_distinguishes_empty_and_absent in workspace_admission_retry::admission_retry_keeps_the_original_driver_detail
    }
}
