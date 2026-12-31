use cma_core_store::agent_worker_transaction::retired_sandbox::rules::*;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

fn a_deleting_agent_ends_deleted() {
    let ends = final_delete(true, AgentStatus::Deleting, AgentStatus::Deleted);
    let unnumbered = final_delete(false, AgentStatus::Deleting, AgentStatus::Deleted);
    let running = final_delete(true, AgentStatus::Ready, AgentStatus::Deleted);
    let still = final_delete(true, AgentStatus::Deleting, AgentStatus::Deleting);
    assert(ends && !unnumbered && !running && !still); // checks final_delete_rule with retired_sandbox_client::a_deleting_agent_ends_deleted in retired_sandbox::a_deleting_agent_ends_deleted
}

fn a_publication_without_a_receipt_needs_its_sandbox() {
    let stop = needs_sandbox(true, false, true);
    let delete = needs_sandbox(false, true, true);
    let neither = needs_sandbox(false, false, true);
    let receipt = needs_sandbox(true, false, false);
    let deleted_receipt = needs_sandbox(false, true, false);
    assert(stop && delete && !neither && !receipt && !deleted_receipt); // checks sandbox_proof_rule with retired_sandbox_client::a_publication_without_a_receipt_needs_its_sandbox in retired_sandbox::a_publication_without_a_receipt_needs_its_sandbox
}

fn a_missing_runtime_needs_the_switch() {
    let missing = AbsentRuntime { stops: true, process_absent: false, runtime_missing: true, accepted: false };
    let refused = refuses_missing_runtime(&missing);
    let accepted = refuses_missing_runtime(&AbsentRuntime { accepted: true, ..missing });
    let proved = refuses_missing_runtime(&AbsentRuntime { process_absent: true, ..missing });
    let present = refuses_missing_runtime(&AbsentRuntime { runtime_missing: false, ..missing });
    let delete = refuses_missing_runtime(&AbsentRuntime { stops: false, ..missing });
    assert(refused && !accepted && !proved && !present && !delete); // checks missing_runtime_rule with retired_sandbox_client::a_missing_runtime_needs_the_switch in retired_sandbox::a_missing_runtime_needs_the_switch
}

}
