use cma_core_store::agent_capacity_recovery::observations::rules::ReportedDisposition;
use cma_core_store::agent_capacity_recovery::settlement::rules::*;
use vstd::prelude::*;

verus! {

fn only_an_ended_agent_supersedes_its_work() {
    let cleanup = claim_is_superseded(ReportedDisposition::CleanupOnly);
    let ended = claim_is_superseded(ReportedDisposition::TerminalPreserved);
    let evidence = claim_is_superseded(ReportedDisposition::EvidenceRequired);
    let parent = claim_is_superseded(ReportedDisposition::ParentNotReady);
    let changed = claim_is_superseded(ReportedDisposition::SourceChanged);
    assert(cleanup && ended && !evidence && !parent && !changed); // checks recovery_claim_superseded_rule with recovery_settlement_client::only_an_ended_agent_supersedes_its_work in recovery_settlement::only_an_ended_agent_supersedes_its_work
}

fn a_worker_holds_only_the_granted_lease() {
    let granted = granted_lease(Some(7u64));
    let waiting = granted_lease(None::<u64>);
    assert(granted == Lease::Granted(7u64) && waiting is Waiting); // checks recovery_claim_lease_rule with recovery_settlement_client::a_worker_holds_only_the_granted_lease in recovery_settlement::a_worker_holds_only_the_granted_lease
}

} // verus!
