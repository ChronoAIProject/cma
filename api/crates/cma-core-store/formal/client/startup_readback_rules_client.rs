use cma_core_store::operation_rules::startup_readback_rules::*;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

pub fn receipt_identity() {
    proof { reveal_strlit("operation"); reveal_strlit("foreign"); reveal_strlit("member"); }
    let agent = ReadyAgentIdentity {
        created_at: "created", creation_fingerprint: "fingerprint", owner: "owner",
        sandbox: "sandbox", workspace: "workspace", worktree: "worktree",
    };
    let claim = ReadyReceiptIdentity {
        operation: "operation", origin: Some(5), member: "member", agent,
        request_digest: "digest", conversation: "conversation", generation: 16,
    };
    let stored = ReadyReceiptFields {
        operation: Some("operation"), origin: Some(5), member: Some("member"),
        created_at: Some("created"), agent, request_digest: Some("digest"),
        status: AgentStatus::WaitingApproval, conversation: Some("conversation"), generation: Some(16),
        worktree_source: Some(true), receiver_epoch: Some(true), proof_matches: true,
        first_command_matches: true, first_command_hold_matches: true,
    };
    let foreign = startup_ready_receipt_identity_step(&claim, &ReadyReceiptFields {
        operation: Some("foreign"), worktree_source: None, receiver_epoch: None, ..stored
    });
    let needs_source = startup_ready_receipt_identity_step(&claim, &ReadyReceiptFields {
        worktree_source: None, receiver_epoch: None, ..stored
    });
    assert(foreign is ForeignClaim && needs_source is CompareWorktreeSource); // checks startup_ready_receipt_identity_rule with startup_readback_rules_client::receipt_identity in startup_readback_rules::ready_receipt_identity_checks_the_original_lineage_before_payloads
    let needs_receiver = startup_ready_receipt_identity_step(&claim, &ReadyReceiptFields {
        receiver_epoch: None, ..stored
    });
    let ready = startup_ready_receipt_identity_step(&claim, &stored);
    assert(needs_receiver is CompareReceiverEpoch && ready is ExactClaim);
}

pub fn reconcile_entry() {
    let row = 84u32;
    let stale = startup_ready_reconcile_step(Some(ReadyReadFence::Stale), Some(Some(&row)));
    let read = startup_ready_reconcile_step(Some(ReadyReadFence::Current), Some(Some(&row)));
    assert(stale is StaleFence && read == ReadyReconcileStep::ReadReceipt(&row)); // checks startup_ready_reconcile_rule with startup_readback_rules_client::reconcile_entry in startup_readback_rules::ready_reconciliation_reads_only_under_the_current_fence
    let absent = startup_ready_reconcile_step::<u32>(Some(ReadyReadFence::Current), Some(None));
    let unasked = startup_ready_reconcile_step(None, Some(Some(&row)));
    assert(absent is Unresolved && unasked is CheckFence);
}

pub fn log_head(claim: u64) {
    let legacy = startup_ready_log_head(claim, ReadyLogHead::Missing, ReadyLogHead::Missing);
    let exact = startup_ready_log_head(8, ReadyLogHead::Recorded(8), ReadyLogHead::Recorded(8));
    let foreign = startup_ready_log_head(8, ReadyLogHead::Recorded(7), ReadyLogHead::Recorded(9));
    assert(legacy == Some(claim) && exact == Some(8) && foreign is None); // checks startup_ready_log_head_rule with startup_readback_rules_client::log_head in startup_readback_rules::ready_log_head_accepts_only_exact_numbered_or_legacy_pairs
    let malformed = startup_ready_log_head(8, ReadyLogHead::Missing, ReadyLogHead::Invalid);
    let older = startup_ready_log_head(8, ReadyLogHead::Recorded(8), ReadyLogHead::Recorded(7));
    assert(malformed is None && older is None);
}

pub fn readback() {
    let command = 19u16;
    let exact = ReadyReadback {
        receipt: Some(ReadyReceiptRead::ExactClaim), parents: Some(true),
        publication: Some(true), worktree: Some(true), first_command: Some(true),
        expected_command: Some(&command), release: Some(true), event: Some(true),
        log_authority: Some(true), segmented_log: Some(ReadyLogRead::Legacy),
        legacy_first: Some(true), legacy_second: Some(true),
    };
    let missing_event = startup_ready_readback_step(&ReadyReadback { event: None, ..exact });
    let both_logs = startup_ready_readback_step(&exact);
    assert(missing_event is ReadEvent && both_logs is Replayed); // checks startup_ready_readback_rule with startup_readback_rules_client::readback in startup_readback_rules::ready_readback_requires_every_effect_in_order
    let missing_second = startup_ready_readback_step(&ReadyReadback { legacy_second: None, ..exact });
    let wrong_second = startup_ready_readback_step(&ReadyReadback { legacy_second: Some(false), ..exact });
    let before_release = startup_ready_readback_step(&ReadyReadback { release: None, ..exact });
    assert(missing_second is ReadLegacySecond && wrong_second is Unresolved);
    assert(before_release == ReadyReadbackStep::CheckRelease(&command));
    let foreign = startup_ready_readback_step(&ReadyReadback {
        receipt: Some(ReadyReceiptRead::ForeignClaim), ..exact
    });
    assert(foreign is Superseded);
}

}
