use cma_core_store::agent_worker_transaction::startup_readback::rules::*;
use cma_sandbox_domain::status::{AgentStatus, WorktreeStatus};
use vstd::prelude::*;

verus! {

fn a_receipt_names_its_claim() {
    proof {
        reveal_strlit("a"); reveal_strlit("bb"); reveal_strlit("ccc"); reveal_strlit("dddd");
        reveal_strlit("other");
    }
    let claim = ReadyClaim { operation: "a", fence: 4, member: "bb", created_at: "ccc", request: "dddd" };
    let own = ReadyReceipt {
        operation: Some("a"), fence: Some(4), member: Some("bb"), created_at: Some("ccc"), request: Some("dddd"),
    };
    let same = receipt_named(&own, &claim);
    let operation = receipt_named(&ReadyReceipt { operation: Some("other"), ..own }, &claim);
    let unnamed = receipt_named(&ReadyReceipt { operation: None, ..own }, &claim);
    let member = receipt_named(&ReadyReceipt { member: Some("other"), ..own }, &claim);
    let created = receipt_named(&ReadyReceipt { created_at: Some("other"), ..own }, &claim);
    let request = receipt_named(&ReadyReceipt { request: Some("other"), ..own }, &claim);
    let fence = receipt_named(&ReadyReceipt { fence: Some(5), ..own }, &claim);
    let negative = receipt_named(&ReadyReceipt { fence: Some(-4), ..own }, &claim);
    let absent = receipt_named(&ReadyReceipt { fence: None, ..own }, &claim);
    assert("other"@.len() == 5 && "a"@.len() == 1 && "bb"@.len() == 2 && "ccc"@.len() == 3 && "dddd"@.len() == 4);
    assert(same && !operation && !unnamed && !member && !created && !request && !fence && !negative && !absent); // checks ready_receipt_rule with startup_readback_client::a_receipt_names_its_claim in startup_readback::a_receipt_names_its_claim
}

fn a_receipt_repeats_the_whole_claim() {
    let all = RepeatedClaim {
        worktree: true, receiver: true, proof: true, first_command: true, first_command_hold: true,
    };
    let whole = claim_repeated(all);
    let worktree = claim_repeated(RepeatedClaim { worktree: false, ..all });
    let receiver = claim_repeated(RepeatedClaim { receiver: false, ..all });
    let proof_changed = claim_repeated(RepeatedClaim { proof: false, ..all });
    let command = claim_repeated(RepeatedClaim { first_command: false, ..all });
    let hold = claim_repeated(RepeatedClaim { first_command_hold: false, ..all });
    assert(whole && !worktree && !receiver && !proof_changed && !command && !hold); // checks ready_repeated_rule with startup_readback_client::a_receipt_repeats_the_whole_claim in startup_readback::a_receipt_repeats_the_whole_claim
}

fn only_a_serving_agent_is_replayed() {
    let ready = still_serving(AgentStatus::Ready, true);
    let working = still_serving(AgentStatus::Working, true);
    let waiting = still_serving(AgentStatus::WaitingApproval, true);
    let paused = still_serving(AgentStatus::Paused, true);
    let stopped = still_serving(AgentStatus::Stopped, true);
    let reopened = still_serving(AgentStatus::Ready, false);
    assert(ready && working && waiting && !paused && !stopped && !reopened); // checks ready_serving_rule with startup_readback_client::only_a_serving_agent_is_replayed in startup_readback::only_a_serving_agent_is_replayed
}

fn a_publication_removes_its_request() {
    let none = OpenRequest { provenance: false, payload: false, skills: false };
    let settled = open_settled(true, true, none);
    let elsewhere = open_settled(false, true, none);
    let detached = open_settled(true, false, none);
    let provenance = open_settled(true, true, OpenRequest { provenance: true, ..none });
    let payload = open_settled(true, true, OpenRequest { payload: true, ..none });
    let skills = open_settled(true, true, OpenRequest { skills: true, ..none });
    assert(settled && !elsewhere && !detached && !provenance && !payload && !skills); // checks ready_settled_rule with startup_readback_client::a_publication_removes_its_request in startup_readback::a_publication_removes_its_request
}

fn an_older_receipt_names_no_skills() {
    let same = skills_kept(Some(true));
    let changed = skills_kept(Some(false));
    let older = skills_kept(None);
    assert(same && !changed && older); // checks ready_skills_rule with startup_readback_client::an_older_receipt_names_no_skills in startup_readback::an_older_receipt_names_no_skills
}

fn a_worktree_is_kept_as_it_was_proved() {
    let kept = worktree_kept(true, WorktreeStatus::Ready, true, true);
    let moved = worktree_kept(false, WorktreeStatus::Ready, true, true);
    let creating = worktree_kept(true, WorktreeStatus::Creating, true, true);
    let changed = worktree_kept(true, WorktreeStatus::Ready, false, true);
    let unstored = worktree_kept(true, WorktreeStatus::Ready, true, false);
    assert(kept && !moved && !creating && !changed && !unstored); // checks ready_worktree_rule with startup_readback_client::a_worktree_is_kept_as_it_was_proved in startup_readback::a_worktree_is_kept_as_it_was_proved
}

fn a_first_command_keeps_its_hold() {
    let kept = command_kept(true, true);
    let other = command_kept(false, true);
    let unfunded = command_kept(true, false);
    assert(kept && !other && !unfunded); // checks ready_command_rule with startup_readback_client::a_first_command_keeps_its_hold in startup_readback::a_first_command_keeps_its_hold
}

fn an_event_names_its_sandbox() {
    proof { reveal_strlit("sandbox"); reveal_strlit("other"); }
    let own = event_named("sandbox", "sandbox", true);
    let foreign = event_named("other", "sandbox", true);
    let another = event_named("sandbox", "sandbox", false);
    assert("sandbox"@.len() == 7 && "other"@.len() == 5);
    assert(own && !foreign && !another); // checks ready_event_rule with startup_readback_client::an_event_names_its_sandbox in startup_readback::an_event_names_its_sandbox
}

fn a_position_is_never_before_the_claim() {
    let older = source_head(3, StoredHead::Absent, StoredHead::Absent);
    let ahead = source_head(3, StoredHead::Number(3), StoredHead::Number(5));
    let behind = source_head(3, StoredHead::Number(3), StoredHead::Number(2));
    let other = source_head(3, StoredHead::Number(4), StoredHead::Number(5));
    let half = source_head(3, StoredHead::Number(3), StoredHead::Absent);
    let damaged = source_head(3, StoredHead::Other, StoredHead::Other);
    assert(older == Some(3u64) && ahead == Some(5u64) && behind is None && other is None && half is None && damaged is None); // checks ready_head_rule with startup_readback_client::a_position_is_never_before_the_claim in startup_readback::a_position_is_never_before_the_claim
}

fn a_log_reaches_both_entries() {
    let at = entries_reached(true, 5, 5);
    let past = entries_reached(true, 5, 9);
    let short = entries_reached(true, 5, 4);
    let changed = entries_reached(false, 5, 5);
    assert(at && past && !short && !changed); // checks ready_entries_rule with startup_readback_client::a_log_reaches_both_entries in startup_readback::a_log_reaches_both_entries
}

fn a_receipt_answers_one_claim_of_a_serving_agent() {
    proof { reveal_strlit("a"); reveal_strlit("bb"); reveal_strlit("ccc"); reveal_strlit("dddd"); reveal_strlit("other"); }
    let claim = ReadyClaim { operation: "a", fence: 4, member: "bb", created_at: "ccc", request: "dddd" };
    let own = ReadyReceipt { operation: Some("a"), fence: Some(4), member: Some("bb"), created_at: Some("ccc"), request: Some("dddd") };
    assert("other"@.len() == 5 && "a"@.len() == 1);
    let all = receipt_answers(&own, &claim, true, AgentStatus::Ready, true);
    let foreign = receipt_answers(&ReadyReceipt { operation: Some("other"), ..own }, &claim, true, AgentStatus::Ready, true);
    let agent = receipt_answers(&own, &claim, false, AgentStatus::Ready, true);
    let stopped = receipt_answers(&own, &claim, true, AgentStatus::Stopped, true);
    let reopened = receipt_answers(&own, &claim, true, AgentStatus::Ready, false);
    assert(all && !foreign && !agent && !stopped && !reopened); // checks ready_answer_rule with startup_readback_client::a_receipt_answers_one_claim_of_a_serving_agent in startup_readback::a_receipt_of_another_claim_supersedes_this_one
}

fn a_publication_stands_with_its_skills() {
    let none = OpenRequest { provenance: false, payload: false, skills: false };
    let settled = publication_kept::<u8>(true, true, none, Some(Ok(true)));
    let older = publication_kept::<u8>(true, true, none, None);
    let changed = publication_kept::<u8>(true, true, none, Some(Ok(false)));
    let detached = publication_kept::<u8>(true, false, none, Some(Ok(true)));
    let unread = publication_kept::<u8>(true, true, none, Some(Err(7u8)));
    let hidden = publication_kept::<u8>(false, true, none, Some(Err(7u8)));
    let partial = publication_kept::<u8>(true, true, OpenRequest { payload: true, ..none }, Some(Err(7u8)));
    assert(settled == Ok::<bool, u8>(true) && older == Ok::<bool, u8>(true) && changed == Ok::<bool, u8>(false) && detached == Ok::<bool, u8>(false) && unread == Err::<bool, u8>(7u8) && hidden == Ok::<bool, u8>(false) && partial == Ok::<bool, u8>(false)); // checks ready_publication_rule with startup_readback_client::a_publication_stands_with_its_skills in startup_readback::a_publication_stands_with_its_skills
}

}
