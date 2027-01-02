use cma_core_store::operation_rules::startup_readback_rules::*;
use cma_sandbox_domain::status::{AgentStatus, WorktreeStatus};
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


pub fn publication_fields() {
    let fields = ReadyPublicationFields {
        provenance: Some(true), attachment: None, pending_provenance: false,
        pending_payload: true, pending_skills: false, has_recorded_skills: true,
        resolved_skills: None,
    };
    let next = startup_ready_publication_read(&fields);
    let pending = startup_ready_publication_read(&ReadyPublicationFields {
        attachment: Some(true), ..fields
    });
    assert(next is CompareAttachment && pending is Unresolved); // checks startup_ready_publication_read_rule with startup_readback_rules_client::publication_fields in startup_readback_rules::ready_publication_comparisons_keep_the_original_error_order
    let recorded = ReadyPublicationFields { attachment: Some(true), pending_payload: false, ..fields };
    let next = startup_ready_publication_read(&recorded);
    let legacy = startup_ready_publication_read(&ReadyPublicationFields {
        has_recorded_skills: false, resolved_skills: Some(false), ..recorded
    });
    assert(next is CompareSkills && legacy is Exact);
    let provenance = startup_ready_publication_read(&ReadyPublicationFields { provenance: None, ..fields });
    let wrong_provenance = startup_ready_publication_read(&ReadyPublicationFields { provenance: Some(false), ..recorded });
    let wrong_attachment = startup_ready_publication_read(&ReadyPublicationFields { attachment: Some(false), ..recorded });
    let pending_provenance = startup_ready_publication_read(&ReadyPublicationFields { pending_provenance: true, ..recorded });
    let pending_skills = startup_ready_publication_read(&ReadyPublicationFields { pending_skills: true, ..recorded });
    let wrong_skills = startup_ready_publication_read(&ReadyPublicationFields { resolved_skills: Some(false), ..recorded });
    let exact_skills = startup_ready_publication_read(&ReadyPublicationFields { resolved_skills: Some(true), ..recorded });
    assert(provenance is CompareProvenance && wrong_provenance is Unresolved && wrong_attachment is Unresolved);
    assert(pending_provenance is Unresolved && pending_skills is Unresolved && wrong_skills is Unresolved && exact_skills is Exact);
}

pub fn worktree_read() {
    proof { reveal_strlit("path"); reveal_strlit("branch"); reveal_strlit("base"); reveal_strlit("other"); }
    let expected = ReadyWorktreePath { path: "path", branch: "branch", base_commit: "base" };
    let actual = ReadyWorktreePath { branch: "other", ..expected };
    let refused = startup_ready_worktree_read(true, WorktreeStatus::Ready, actual, expected, None);
    let read = startup_ready_worktree_read(true, WorktreeStatus::Ready, expected, expected, None);
    assert(refused is Unresolved && read is EncodeWorktree); // checks startup_ready_worktree_read_rule with startup_readback_rules_client::worktree_read in startup_readback_rules::ready_worktree_exact_coordinates_precede_encoding
    let older = startup_ready_worktree_read(true, WorktreeStatus::Creating, expected, expected, Some(true));
    let exact = startup_ready_worktree_read(true, WorktreeStatus::Ready, expected, expected, Some(true));
    assert(older is Unresolved && exact is Exact);
    let wrong_parent = startup_ready_worktree_read(false, WorktreeStatus::Ready, expected, expected, None);
    let wrong_path = startup_ready_worktree_read(true, WorktreeStatus::Ready, ReadyWorktreePath { path: "other", ..expected }, expected, None);
    let wrong_base = startup_ready_worktree_read(true, WorktreeStatus::Ready, ReadyWorktreePath { base_commit: "other", ..expected }, expected, None);
    let wrong_postimage = startup_ready_worktree_read(true, WorktreeStatus::Ready, expected, expected, Some(false));
    assert(wrong_parent is Unresolved && wrong_path is Unresolved && wrong_base is Unresolved && wrong_postimage is Unresolved);
}


pub fn sandbox_event_read() {
    proof { reveal_strlit("sandbox"); reveal_strlit("agent"); reveal_strlit("foreign"); }
    let change = ReadyEventKind { agent: "agent", from: AgentStatus::Starting, to: AgentStatus::Ready };
    let event = ReadyEvent { sandbox: "sandbox", sequence: 38, change: Some(change) };
    let foreign = startup_ready_event_read("sandbox", "foreign", Some(event), None);
    let read = startup_ready_event_read("sandbox", "agent", Some(event), None);
    assert(foreign is Unresolved && read == ReadyEventRead::ReadStored(38)); // checks startup_ready_event_read_rule with startup_readback_rules_client::sandbox_event_read in startup_readback_rules::ready_event_binds_exact_agent_and_transition_before_read
    let lost = startup_ready_event_read("sandbox", "agent", Some(event), Some(false));
    let exact = startup_ready_event_read("sandbox", "agent", Some(event), Some(true));
    assert(lost is Unresolved && exact is Exact);
    let absent = startup_ready_event_read("sandbox", "agent", None, None);
    let no_change = startup_ready_event_read("sandbox", "agent", Some(ReadyEvent { change: None, ..event }), None);
    let foreign_sandbox = startup_ready_event_read("foreign", "agent", Some(event), None);
    let wrong_from = startup_ready_event_read("sandbox", "agent", Some(ReadyEvent {
        change: Some(ReadyEventKind { from: AgentStatus::Ready, ..change }), ..event
    }), None);
    let wrong_to = startup_ready_event_read("sandbox", "agent", Some(ReadyEvent {
        change: Some(ReadyEventKind { to: AgentStatus::Starting, ..change }), ..event
    }), None);
    assert(absent is Unresolved && no_change is Unresolved && foreign_sandbox is Unresolved && wrong_from is Unresolved && wrong_to is Unresolved);
}

}
