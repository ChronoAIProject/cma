use cma_core_store::work_lease_update::rules::*;
use vstd::prelude::*;

verus! {
    pub fn historical_step_requires_an_unpromoted_work_record() {
        let legacy = Some(WorkFormatFields { authority_protocol: false, historical_step: false });
        let current = Some(WorkFormatFields { authority_protocol: true, historical_step: false });
        let missing = retain_work_step(true, None);
        let workspace = retain_work_step(false, legacy);
        let sandbox = retain_work_step(true, legacy);
        let promoted = retain_work_step(true, current);
        assert(!missing && !workspace && sandbox && !promoted); // checks retain_work_step_rule as work-lease-update-historical with work_lease_update_client::historical_step_requires_an_unpromoted_work_record in work_lease_update::replacement_and_acquisition_keep_lease_and_schema_contracts
    }

    pub fn only_renewed_v1_uses_short_acquisition() {
        let short = acquisition_is_short(Some("renewed_v1"));
        let future = acquisition_is_short(Some("renewed_v2"));
        let absent = acquisition_is_short(None);
        assert(short && !future && !absent); // checks acquisition_short_rule as work-lease-update-short with work_lease_update_client::only_renewed_v1_uses_short_acquisition in work_lease_update::replacement_and_acquisition_keep_lease_and_schema_contracts
    }
}
