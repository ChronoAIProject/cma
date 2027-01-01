use cma_core_store::agent_admission::records::rules::*;
use cma_core_store::agent_admission_replay_source::rules::ReplayRead;
use vstd::prelude::*;

verus! {

fn only_a_transaction_reads_without_a_snapshot() {
    let transaction = reads_snapshot(ReplayRead::Transaction);
    let snapshot = reads_snapshot(ReplayRead::Snapshot);
    let uncertain = reads_snapshot(ReplayRead::UncertainSnapshot);
    assert(!transaction && snapshot && uncertain); // checks admission_replay_snapshot_rule with admission_records_client::only_a_transaction_reads_without_a_snapshot in admission_records::a_replay_reads_in_the_mode_of_its_caller
}

fn a_binding_has_one_shape_and_one_owner() {
    proof { reveal_strlit("owner"); reveal_strlit("key"); reveal_strlit("other"); }
    let own = ReuseBinding { version: Some(2), has_publication: true, owner: Some("owner"), creation_key: Some("key") };
    let second = binding_is_request(own, "owner", "key");
    let first = binding_is_request(ReuseBinding { version: Some(1), has_publication: false, ..own }, "owner", "key");
    let unpublished = binding_is_request(ReuseBinding { has_publication: false, ..own }, "owner", "key");
    let early = binding_is_request(ReuseBinding { version: Some(1), ..own }, "owner", "key");
    let later = binding_is_request(ReuseBinding { version: Some(3), ..own }, "owner", "key");
    let owner = binding_is_request(own, "other", "key");
    let key = binding_is_request(ReuseBinding { creation_key: None, ..own }, "owner", "key");
    assert(second && first && !unpublished && !early && !later && !owner && !key); // checks reuse_binding_rule with admission_records_client::a_binding_has_one_shape_and_one_owner in admission_records::a_binding_names_its_agent_only_for_its_request
}

fn a_binding_hands_out_its_agent_for_its_request() {
    proof { reveal_strlit("request"); reveal_strlit("other"); }
    let own = bound_agent(Some("request"), "request", Some("agent"));
    let changed = bound_agent(Some("other"), "request", None);
    let unnamed = bound_agent(Some("request"), "request", None);
    let blank = bound_agent(None, "request", Some("agent"));
    assert(own == Ok::<&str, BindingRefusal>("agent") && changed == Err::<&str, BindingRefusal>(BindingRefusal::OtherRequest) && unnamed == Err::<&str, BindingRefusal>(BindingRefusal::NoAgent) && blank == Err::<&str, BindingRefusal>(BindingRefusal::OtherRequest)); // checks reuse_target_rule with admission_records_client::a_binding_hands_out_its_agent_for_its_request in admission_records::a_binding_names_its_agent_only_for_its_request
}

fn an_unproved_start_is_refused() {
    proof { reveal_strlit("start_agent"); reveal_strlit("stop_agent"); }
    let command = startup_proof(true, Some("start_agent"));
    let started = startup_proof(false, Some("start_agent"));
    let stopped = startup_proof(false, Some("stop_agent"));
    let settled = startup_proof(false, None);
    assert(command is Witness && started is Refused && stopped is Unneeded && settled is Unneeded); // checks admission_startup_proof_rule with admission_records_client::an_unproved_start_is_refused in admission_records::a_startup_is_proved_by_its_first_command
}

fn a_replay_answers_only_its_own_request() {
    proof { reveal_strlit("workspace"); reveal_strlit("other"); }
    let nothing = replay_answer(ReplayFact::Absent { bound: false });
    let lost = replay_answer(ReplayFact::Absent { bound: true });
    let bound = replay_answer(ReplayFact::Bound { workspace: "workspace", requested: "workspace", same_profile: true });
    let moved = replay_answer(ReplayFact::Bound { workspace: "workspace", requested: "other", same_profile: true });
    let profile = replay_answer(ReplayFact::Bound { workspace: "workspace", requested: "workspace", same_profile: false });
    let keyed = replay_answer(ReplayFact::Keyed { same_request: true });
    let changed = replay_answer(ReplayFact::Keyed { same_request: false });
    assert(nothing is NoReplay && lost is Damaged && bound is Existing && moved is Damaged && profile is Damaged && keyed is Existing && changed is Conflict); // checks admission_replay_answer_rule with admission_records_client::a_replay_answers_only_its_own_request in admission_records::only_the_same_request_gets_its_earlier_agent
}

fn an_unknown_admission_needs_every_record() {
    let complete = CreatedAgreement { workspace: true, sandbox: true, worktree: true, agent: true, startup: Some((true, true)), provenance: true, initial_log: true, worktree_event: true, agent_event: true, revival: Some(true) };
    let stands = created_receipt_stands(complete);
    let unrevived = created_receipt_stands(CreatedAgreement { revival: None, ..complete });
    let lost = created_receipt_stands(CreatedAgreement { revival: Some(false), ..complete });
    let hold = created_receipt_stands(CreatedAgreement { startup: Some((true, false)), ..complete });
    let absent = created_receipt_stands(CreatedAgreement { startup: None, ..complete });
    let event = created_receipt_stands(CreatedAgreement { agent_event: false, ..complete });
    assert(stands && unrevived && !lost && !hold && !absent && !event); // checks created_receipt_rule with admission_records_client::an_unknown_admission_needs_every_record in admission_records::an_unknown_admission_stands_only_complete
}

fn an_unknown_commit_needs_the_selected_agent() {
    proof { reveal_strlit("agent"); reveal_strlit("worktree"); reveal_strlit("other"); }
    let missing = admission_readback(ReadbackFact::Missing);
    let same = admission_readback(ReadbackFact::Existing { same: true });
    let changed = admission_readback(ReadbackFact::Existing { same: false });
    let reused = admission_readback(ReadbackFact::Reused { recorded: true, agent: ("agent", "agent"), worktree: ("worktree", "worktree"), same_entry: true });
    let unrecorded = admission_readback(ReadbackFact::Reused { recorded: false, agent: ("agent", "agent"), worktree: ("worktree", "worktree"), same_entry: true });
    let foreign = admission_readback(ReadbackFact::Reused { recorded: true, agent: ("agent", "other"), worktree: ("worktree", "worktree"), same_entry: true });
    let moved = admission_readback(ReadbackFact::Reused { recorded: true, agent: ("agent", "agent"), worktree: ("worktree", "other"), same_entry: true });
    assert(missing is Unresolved && same is Confirmed && changed is Other && reused is Confirmed && unrecorded is Unresolved && foreign is Other && moved is Other); // checks admission_readback_rule with admission_records_client::an_unknown_commit_needs_the_selected_agent in admission_records::a_reuse_is_confirmed_only_with_its_publication
}

} // verus!
