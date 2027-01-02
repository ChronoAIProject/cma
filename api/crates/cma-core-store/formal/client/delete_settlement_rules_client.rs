use cma_core_store::operation_rules::delete_settlement_rules::*;
use cma_operation_runner::fenced_timeout::delete_agent_rules::DeleteClaimPath;
use cma_sandbox_domain::{
    profiles::WorkspaceProfileRef,
    status::{AgentStatus, SandboxStatus, WorktreeStatus},
};
use cma_types::WorkspaceProfileId;
use vstd::prelude::*;

verus! {

pub fn only_exact_owner_and_write_claim() {
    proof {
        reveal_strlit("member");
        reveal_strlit("foreign");
    }
    let scan = delete_claim_gate(DeleteClaimGate::Scan { limit: 1, buckets: 1, protocol: 1 }, 1);
    let empty = delete_claim_gate(DeleteClaimGate::Scan { limit: 1, buckets: 0, protocol: 1 }, 1);
    let foreign_scope = delete_claim_gate(DeleteClaimGate::Candidate { in_scope: false, protocol: 1 }, 1);
    let observed = DeleteClaimOwner { agent: "agent", member: "member", protocol: 1, epoch: 2 };
    let owner = delete_claim_gate(DeleteClaimGate::Owner { observed: Some(observed), agent: "agent", member: "member", protocol: 1 }, 1);
    let alien = delete_claim_gate(DeleteClaimGate::Owner { observed: Some(observed), agent: "agent", member: "foreign", protocol: 1 }, 1);
    let expired = delete_claim_gate(DeleteClaimGate::Owner { observed: Some(DeleteClaimOwner { epoch: 0, ..observed }), agent: "agent", member: "member", protocol: 1 }, 1);
    let missing = delete_claim_gate(DeleteClaimGate::Written(0), 1);
    let one = delete_claim_gate(DeleteClaimGate::Written(1), 1);
    let multiple = delete_claim_gate(DeleteClaimGate::Written(2), 1);
    assert(scan && !empty && !foreign_scope && owner && !alien && !expired && !missing && one && !multiple); // checks agent_delete_claim_gate_rule with delete_settlement_rules_client::only_exact_owner_and_write_claim in delete_settlement_rules::only_exact_owner_and_write_claim
}

pub fn claim_park_does_not_reuse_a_previous_proof() {
    let hold = delete_claim_park::<u64>(DeleteClaimPark::Hold, 4, 4);
    let retained = delete_claim_park::<u64>(DeleteClaimPark::Proceed, 4, 4);
    let crossed = delete_claim_park::<u64>(DeleteClaimPark::Proceed, 4, 5);
    let retry = delete_claim_park(DeleteClaimPark::Retry(31u64), 4, 5);
    assert(hold is Hold && retained is KeepProof && crossed is ClearProof && (retry matches DeleteClaimParkWrite::WriteRetry(value) && value == 31)); // checks agent_delete_claim_park_rule with delete_settlement_rules_client::claim_park_does_not_reuse_a_previous_proof in delete_settlement_rules::claim_park_does_not_reuse_a_previous_proof
}

pub fn undispatched_delete_requires_the_exact_empty_profile_reservation() {
    proof {
        reveal_strlit("start");
        reveal_strlit("other");
        reveal_strlit("profile");
    }
    let profiles = [WorkspaceProfileRef { id: WorkspaceProfileId("profile".to_owned()), revision: 3 }];
    let snapshot = DeleteUndispatched {
        agent_origin: Some("start"), sandbox_origin: Some("start"), sandbox_status: SandboxStatus::Active,
        workspace_slot: Some(0), workspace_profile: "profile", workspace_profile_revision: 3, parent_profiles: &profiles,
        worktree_status: WorktreeStatus::Creating, no_runtime_effects: true, markers: &[false], arrays: &[Some(0)],
    };
    let exact = delete_undispatched(snapshot);
    let foreign = delete_undispatched(DeleteUndispatched { sandbox_origin: Some("other"), ..snapshot });
    let wrong_profile = delete_undispatched(DeleteUndispatched { workspace_profile_revision: 2, ..snapshot });
    let ready = delete_undispatched(DeleteUndispatched { worktree_status: WorktreeStatus::Ready, ..snapshot });
    let retained = delete_undispatched(DeleteUndispatched { markers: &[true], ..snapshot });
    let absent = delete_undispatched(DeleteUndispatched { arrays: &[None], ..snapshot });
    assert(exact && !foreign && !wrong_profile && !ready && !retained && !absent); // checks agent_delete_undispatched_rule with delete_settlement_rules_client::undispatched_delete_requires_the_exact_empty_profile_reservation in delete_settlement_rules::undispatched_delete_requires_the_exact_empty_profile_reservation
}

pub fn paused_finality_precedes_the_empty_journal() {
    proof {
        reveal_strlit("offline");
        reveal_strlit("undispatched");
    }
    let paused = delete_local_finality(AgentStatus::Deleting, SandboxStatus::Paused, false, true);
    let runtime = delete_local_finality(AgentStatus::Deleting, SandboxStatus::Paused, true, true);
    let receiver = delete_local_finality(AgentStatus::Deleting, SandboxStatus::Paused, true, false);
    let other = delete_local_finality(AgentStatus::Stopping, SandboxStatus::Paused, false, true);
    assert((paused matches Some(plan) && plan.path is Offline && plan.receipt_kind@ == "offline"@) && (runtime matches Some(plan) && plan.path is Undispatched && plan.receipt_kind@ == "undispatched"@) && receiver is None && other is None); // checks agent_delete_local_finality_rule with delete_settlement_rules_client::paused_finality_precedes_the_empty_journal in delete_settlement_rules::paused_finality_precedes_the_empty_journal
}

pub fn local_delete_commits_only_applied_history() {
    let written = delete_local_publication::<u64, u64>(Ok((DeleteLocalWrite::Applied, Some(5))));
    let incomplete = delete_local_publication::<u64, u64>(Ok((DeleteLocalWrite::Applied, None)));
    let superseded = delete_local_publication::<u64, u64>(Ok((DeleteLocalWrite::Superseded, Some(5))));
    let stale = delete_local_publication::<u64, u64>(Ok((DeleteLocalWrite::StaleFence, Some(5))));
    let error = delete_local_publication::<u64, u64>(Err(6));
    assert((written matches DeleteLocalPublication::Commit(value) && value == 5) && incomplete is Abort && superseded is Abort && stale is Abort && (error matches DeleteLocalPublication::AbortError(value) && value == 6)); // checks agent_delete_local_write_rule with delete_settlement_rules_client::local_delete_commits_only_applied_history in delete_settlement_rules::local_delete_commits_only_applied_history
}

pub fn claim_retry_distinguishes_open_begin_abort_and_completion() {
    let open = delete_claim_attempt::<u64, u64>(DeleteClaimAttempt::Open(Err(DeleteClaimError::Transient)));
    let begin = delete_claim_attempt::<u64, u64>(DeleteClaimAttempt::Begin(Err(DeleteClaimError::Terminal(1))));
    let lost = delete_claim_attempt::<u64, u64>(DeleteClaimAttempt::Stage(Ok(None)));
    let transient = delete_claim_attempt::<u64, u64>(DeleteClaimAttempt::Stage(Err(DeleteClaimError::Transient)));
    let fatal = delete_claim_attempt::<u64, u64>(DeleteClaimAttempt::Stage(Err(DeleteClaimError::Terminal(2))));
    let finished = delete_claim_attempt::<u64, u64>(DeleteClaimAttempt::Finish(Some(3)));
    assert(open is Retry && (begin matches DeleteClaimRetry::Fail(1)) && lost is AbortEmpty && transient is AbortRetry && (fatal matches DeleteClaimRetry::AbortError(2)) && (finished matches DeleteClaimRetry::Use(3))); // checks agent_delete_claim_attempt_rule with delete_settlement_rules_client::claim_retry_distinguishes_open_begin_abort_and_completion in delete_settlement_rules::claim_retry_distinguishes_open_begin_abort_and_completion
}

pub fn unknown_delete_needs_exact_history_and_time() {
    let local = delete_claim_commit::<u64, u64, u64>(DeleteClaimCommit::Committed { settled_locally: true });
    let remote = delete_claim_commit::<u64, u64, u64>(DeleteClaimCommit::Committed { settled_locally: false });
    let retry = delete_claim_commit::<u64, u64, u64>(DeleteClaimCommit::Retry);
    let exact = delete_claim_commit(DeleteClaimCommit::Unknown { local: Some(1u64), time: Some(2u64), error: 3u64 });
    let missing = delete_claim_commit::<u64, u64, u64>(DeleteClaimCommit::Unknown { local: Some(1), time: None, error: 3 });
    let unconfirmed = delete_claim_commit::<u64, u64, u64>(DeleteClaimCommit::Readback { exact: false, error: 9 });
    let confirmed = delete_claim_commit::<u64, u64, u64>(DeleteClaimCommit::Readback { exact: true, error: 9 });
    assert(local is NoClaim && remote is ReturnClaim && retry is NoClaim && (exact matches DeleteClaimCommitAction::Readback { local: 1, time: 2, error: 3 }) && (missing matches DeleteClaimCommitAction::Unavailable(3)) && (unconfirmed matches DeleteClaimCommitAction::Unavailable(9)) && confirmed is NoClaim); // checks agent_delete_local_commit_rule with delete_settlement_rules_client::unknown_delete_needs_exact_history_and_time in delete_settlement_rules::unknown_delete_needs_exact_history_and_time
}

pub fn paused_delete_uses_exact_ready_then_pinned_open() {
    proof {
        reveal_strlit("/foreign");
        reveal_strlit("/ours");
        reveal_strlit("workspace");
        reveal_strlit("foreign");
    }
    let missing = delete_paused_evidence(DeletePausedEvidence::Fence(None));
    let zero = delete_paused_evidence(DeletePausedEvidence::Fence(Some(0)));
    let fence = delete_paused_evidence(DeletePausedEvidence::Fence(Some(7)));
    let target = DeletePausedTarget { agent: "ours", workspace: "workspace", worktree: "tree", worktree_path: "/ours" };
    let ready = DeletePausedReady { agent: Some("ours"), worktree_path: Some("/ours"), key: Some("ready-key") };
    let wrong_ready = DeletePausedReady { agent: Some("ours"), worktree_path: Some("/foreign"), key: Some("wrong") };
    let pinned = DeletePausedOpen { agent: Some("ours"), workspace: Some("workspace"), worktree: Some("tree"), key: Some("open-key") };
    let wrong_pinned = DeletePausedOpen { agent: Some("ours"), workspace: Some("foreign"), worktree: Some("tree"), key: Some("wrong") };
    let exact_ready = delete_paused_evidence(DeletePausedEvidence::Materialization { ready, pinned, target });
    let exact_open = delete_paused_evidence(DeletePausedEvidence::Materialization { ready: wrong_ready, pinned, target });
    let neither = delete_paused_evidence(DeletePausedEvidence::Materialization { ready: wrong_ready, pinned: wrong_pinned, target });
    let journal = delete_paused_evidence(DeletePausedEvidence::Journal {
        no_runtime_effects: true, markers: &[false], arrays: &[Some(0), Some(0)], workspace_control: false,
    });
    let missing_proof = delete_paused_evidence(DeletePausedEvidence::Journal {
        no_runtime_effects: false, markers: &[false], arrays: &[Some(0), Some(0)], workspace_control: false,
    });
    let missing_array = delete_paused_evidence(DeletePausedEvidence::Journal {
        no_runtime_effects: true, markers: &[false], arrays: &[Some(0), None], workspace_control: false,
    });
    let nonempty_array = delete_paused_evidence(DeletePausedEvidence::Journal {
        no_runtime_effects: true, markers: &[false], arrays: &[Some(0), Some(1)], workspace_control: false,
    });
    let retained_marker = delete_paused_evidence(DeletePausedEvidence::Journal {
        no_runtime_effects: true, markers: &[true], arrays: &[Some(0), Some(0)], workspace_control: false,
    });
    let workspace = delete_paused_evidence(DeletePausedEvidence::Journal {
        no_runtime_effects: true, markers: &[false], arrays: &[Some(0), None], workspace_control: true,
    });
    let manual = delete_paused_evidence(DeletePausedEvidence::ManualException(true));
    let automatic = delete_paused_evidence(DeletePausedEvidence::ManualException(false));
    assert(journal is WithoutKey && missing_array is Conflict && nonempty_array is Conflict && retained_marker is Conflict && missing_proof is Conflict && workspace is CheckManualException);
    assert(missing is Conflict && zero is Conflict && (fence matches DeletePausedAction::ReadMaterialization(n) && n == 7) && (exact_ready matches DeletePausedAction::UseKey(key) && key@ == "ready-key"@) && (exact_open matches DeletePausedAction::UseKey(key) && key@ == "open-key"@) && neither is ReadJournal && journal is WithoutKey && missing_proof is Conflict && missing_array is Conflict && nonempty_array is Conflict && retained_marker is Conflict && workspace is CheckManualException && manual is WithoutKey && automatic is Conflict); // checks agent_delete_paused_evidence_rule with delete_settlement_rules_client::paused_delete_uses_exact_ready_then_pinned_open in delete_settlement_rules::paused_delete_uses_exact_ready_then_pinned_open
}

pub fn paused_delete_without_a_key_needs_both_observations() {
    let empty = delete_paused_journal(true, &[false], &[Some(0), Some(0)], false);
    let effects = delete_paused_journal(false, &[false], &[Some(0), Some(0)], false);
    let marker = delete_paused_journal(true, &[true], &[Some(0), Some(0)], false);
    let missing = delete_paused_journal(true, &[false], &[Some(0), None], false);
    let entry = delete_paused_journal(true, &[false], &[Some(0), Some(1)], false);
    let workspace = delete_paused_journal(true, &[false], &[Some(0), None], true);
    assert(empty is WithoutKey && effects is Conflict && marker is Conflict && missing is Conflict && entry is Conflict && workspace is CheckManualException); // checks agent_delete_paused_journal_rule as agent-delete-paused-no-key with delete_settlement_rules_client::paused_delete_without_a_key_needs_both_observations in delete_settlement_rules::paused_delete_without_a_key_needs_both_observations
}

} // verus!
