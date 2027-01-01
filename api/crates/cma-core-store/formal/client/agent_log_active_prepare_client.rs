use cma_core_store::agent_log_segments::active_proof::prepare_command::rules::permits_readback;
use cma_kit_mongo::transactions::CommitResolution;
use vstd::prelude::*;

verus! {

pub fn uncertain_commit_still_requires_exact_readback() {
    let committed = permits_readback::<u8>(&CommitResolution::Committed);
    let uncertain = permits_readback(&CommitResolution::Unknown(1u8));
    let retried = permits_readback(&CommitResolution::Retry(1u8));
    let failed = permits_readback(&CommitResolution::Failed(1u8));
    assert(committed && uncertain && !retried && !failed); // checks active_prepare_readback_rule with agent_log_active_prepare_client::uncertain_commit_still_requires_exact_readback in active_certificate_prepare::active_preparation_reads_back_only_success_or_unknown
}

}
