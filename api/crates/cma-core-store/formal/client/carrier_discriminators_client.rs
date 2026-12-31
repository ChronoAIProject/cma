use cma_core_store::agent_capacity_recovery::carrier_discriminators::*;
use vstd::prelude::*;

verus! {
    fn exact_work_version() {
        let current = recovery_work_version_matches(Some(1));
        assert(current);
        let unsupported = recovery_work_version_matches(Some(2));
        assert(!unsupported); // checks recovery_work_version_rule with carrier_discriminators_client::exact_work_version in recovery_carrier_discriminators::work_version_requires_the_original_bson_integer
    }

    fn exact_work_phases() {
        let admitted = recovery_work_phase_matches("admitted");
        let attaching = recovery_work_phase_matches("attaching");
        let completed = recovery_work_phase_matches("completed");
        let superseded = recovery_work_phase_matches("superseded");
        assert(admitted && attaching && completed && superseded); // checks recovery_work_phase_rule with carrier_discriminators_client::exact_work_phases in recovery_carrier_discriminators::work_phases_keep_all_and_only_the_original_tags
    }

    fn exact_generic_digest_size() {
        let full = recovery_result_digest_size_matches(Some(32));
        let missing = recovery_result_digest_size_matches(None);
        assert(full && !missing);
        let abbreviated = recovery_result_digest_size_matches(Some(31));
        assert(!abbreviated); // checks recovery_result_digest_shape_rule with carrier_discriminators_client::exact_generic_digest_size in recovery_carrier_discriminators::result_digest_requires_generic_binary_at_exact_length
    }

    fn exact_open_step() {
        proof { reveal_strlit("open"); reveal_strlit("open_conversation"); }
        let original = recovery_open_step_matches("open_conversation");
        assert(original);
        let shortened = recovery_open_step_matches("open");
        assert(!shortened); // checks recovery_open_step_rule with carrier_discriminators_client::exact_open_step in recovery_carrier_discriminators::open_step_keeps_its_exact_stored_tag
    }
}
