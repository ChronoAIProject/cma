use cma_core_store::agent_log_segments::active_proof::prepare_command::rules::{
    permits_readback, CommitDisposition,
};
use vstd::prelude::*;

verus! {

pub fn uncertain_commit_still_requires_exact_readback(disposition: CommitDisposition) {
    let actual = permits_readback(disposition);
    let committed = permits_readback(CommitDisposition::Committed);
    let uncertain = permits_readback(CommitDisposition::Unknown);
    let refused = permits_readback(CommitDisposition::Refused);
    assert(actual == (disposition is Committed || disposition is Unknown) && committed && uncertain && !refused); // checks active_prepare_readback_rule with agent_log_active_prepare_client::uncertain_commit_still_requires_exact_readback in active_certificate_prepare::active_preparation_reads_back_only_success_or_unknown
}

}
