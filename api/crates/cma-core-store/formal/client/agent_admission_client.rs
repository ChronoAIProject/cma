use cma_core_store::agent_admission::rules::*;
use vstd::prelude::*;

verus! {

fn an_admission_raises_both_counters() {
    let next = workspace_successor(7, 41);
    let no_number = workspace_successor(u64::MAX, 41);
    let no_revision = workspace_successor(7, u64::MAX);
    assert(next == Some((8u64, 42u64)) && no_number is None && no_revision is None); // checks admission_workspace_rule with agent_admission_client::an_admission_raises_both_counters in agent_admission::an_admission_takes_one_worktree_number_and_one_revision
}

fn a_duplicate_is_named_by_its_target() {
    let aggregate = insert_refusal(InsertTarget::Aggregate, true, true);
    let agent = insert_refusal(InsertTarget::Agent, true, true);
    let log = insert_refusal(InsertTarget::Log, false, true);
    let unknown = insert_refusal(InsertTarget::Log, true, true);
    let other = insert_refusal(InsertTarget::Agent, false, false);
    assert(aggregate is Duplicate && agent is AgentDuplicate && log is SequenceConflict && unknown is Driver && other is Driver); // checks admission_insert_rule with agent_admission_client::a_duplicate_is_named_by_its_target in agent_admission::a_failed_insert_is_named_by_what_it_wrote
}

fn only_an_equal_artifact_counts() {
    let equal = |left: &u8, right: &u8| -> (same: bool) ensures same == (*left == *right) { *left == *right };
    let (stored, own, other) = (4u8, 4u8, 5u8);
    let same = exact_artifact(Some(&stored), &own, equal);
    let foreign = exact_artifact(Some(&stored), &other, equal);
    let missing = exact_artifact(None, &own, equal);
    assert(same == Ok::<bool, OtherArtifact>(true) && foreign is Err && missing == Ok::<bool, OtherArtifact>(false)); // checks exact_artifact_rule with agent_admission_client::only_an_equal_artifact_counts in agent_admission::only_the_exact_artifact_counts
}

fn a_replay_repeats_the_admitted_input() {
    proof { reveal_strlit("text"); reveal_strlit("other"); }
    let text = FirstInput { purpose: Some(PromptPurpose::Task), payload: "text" };
    let setup = FirstInput { purpose: Some(PromptPurpose::Setup), payload: "text" };
    let other = FirstInput { purpose: Some(PromptPurpose::Task), payload: "other" };
    let recorded = replay_input_matches(ReplayInput { recorded: Some(true), requested: Some(text), retained: None });
    let changed = replay_input_matches(ReplayInput { recorded: Some(false), requested: Some(text), retained: Some(text) });
    let empty = replay_input_matches(ReplayInput { recorded: None, requested: None, retained: Some(text) });
    let kept = replay_input_matches(ReplayInput { recorded: None, requested: Some(text), retained: Some(text) });
    let lost = replay_input_matches(ReplayInput { recorded: None, requested: Some(text), retained: None });
    let purpose = replay_input_matches(ReplayInput { recorded: None, requested: Some(text), retained: Some(setup) });
    let payload = replay_input_matches(ReplayInput { recorded: None, requested: Some(text), retained: Some(other) });
    assert(recorded && !changed && empty && kept && !lost && !purpose && !payload); // checks admission_replay_input_rule with agent_admission_client::a_replay_repeats_the_admitted_input in agent_admission::a_replay_must_carry_the_admitted_input
}

fn a_timed_session_reads_its_snapshot() {
    let timed = session_reads_snapshot(Some((4, 1)));
    let plain = session_reads_snapshot(None);
    assert(timed && !plain); // checks session_snapshot_rule with agent_admission_client::a_timed_session_reads_its_snapshot in agent_admission::evidence_is_read_in_the_snapshot_of_its_session
}

} // verus!
