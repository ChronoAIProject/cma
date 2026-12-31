use cma_core_store::workspace_publication_save::rules::*;
use vstd::prelude::*;

verus! {
    pub fn only_a_new_pin_uses_the_pin_retry_stage(recovery: bool, target: &'static str) {
        let stage = save_retry_stage(SaveRetryFacts {
            retry_enabled: true,
            renews_ordinary_work: true,
            creates_workspace: true,
            has_prepare_recovery: recovery,
            current_status: "preparing",
            target_status: target,
            current_is_initial: true,
            target_is_initial: true,
            current_execution: false,
            target_execution: true,
        });
        let pin = save_retry_stage(SaveRetryFacts {
            retry_enabled: true,
            renews_ordinary_work: true,
            creates_workspace: true,
            has_prepare_recovery: false,
            current_status: "preparing",
            target_status: "preparing",
            current_is_initial: true,
            target_is_initial: true,
            current_execution: false,
            target_execution: true,
        });
        assert((stage is None <==> recovery) && (stage matches Some(value) ==> (value@ == "pre_effect_pin"@ <==> target@ == "preparing"@)) && (pin matches Some(value) && value@ == "pre_effect_pin"@)); // checks save_retry_stage_rule as workspace-save-retry-stage with workspace_publication_save_client::only_a_new_pin_uses_the_pin_retry_stage in workspace_publication_save::save_retry_distinguishes_pin_save_and_unobserved_paths
    }
}
