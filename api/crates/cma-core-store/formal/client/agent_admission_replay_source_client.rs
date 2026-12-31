use cma_core_store::agent_admission_replay_source::rules::*;
use vstd::prelude::*;

verus! {

fn uncertain_replay_is_report_only(read: ReplayRead) {
    let plan = replay_source_plan(read);
    let transaction = replay_source_plan(ReplayRead::Transaction);
    let snapshot = replay_source_plan(ReplayRead::Snapshot);
    let uncertain = replay_source_plan(ReplayRead::UncertainSnapshot);
    assert((read == ReplayRead::UncertainSnapshot <==> plan == ReplaySourcePlan::SnapshotReportOnly) && transaction == ReplaySourcePlan::Transaction && snapshot == ReplaySourcePlan::SnapshotQuarantine && uncertain == ReplaySourcePlan::SnapshotReportOnly); // checks admission_replay_source_rule with agent_admission_replay_source_client::uncertain_replay_is_report_only in agent_admission_replay_source::replay_modes_keep_the_original_snapshot_policy
}

fn first_event_is_never_replaced(prior: Option<u64>, observed: u64) {
    let selected = retain_first(prior, observed);
    let first = retain_first::<u64>(None, 7);
    let later = retain_first(Some(7u64), 8);
    assert((prior.is_some() ==> selected == prior) && first == Some(7u64) && later == Some(7u64)); // checks admission_replay_first_rule with agent_admission_replay_source_client::first_event_is_never_replaced in agent_admission_replay_source::retained_initial_entry_is_never_replaced
}

}
