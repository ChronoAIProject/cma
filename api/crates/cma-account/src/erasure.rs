//! Decisions applied by account record erasure and retirement adapters.

use crate::work_policy::{append_completed_step, AccountDeletionStatus};
use std::collections::BTreeMap;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("erasure_spec.rs");

/// Protect an organization sandbox or a row linked to a protected resource.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures protection_rule(organization_sandbox, protected_link, result)))]
pub fn protects_record(organization_sandbox: bool, protected_link: bool) -> bool {
    organization_sandbox || protected_link
}

/// Retain the account's billing state until pending delivery and windows settle.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures billing_rule(pending, windows, result)))]
pub fn unsettled_billing(pending: bool, windows: usize) -> bool {
    pending || windows > 0
}

/// A missing or malformed timestamp supplies no authority to purge.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grace_rule(purge_after_ms, observed_ms, result)))]
pub fn purge_deadline_elapsed(purge_after_ms: Option<i64>, observed_ms: Option<i64>) -> bool {
    matches!((purge_after_ms, observed_ms), (Some(deadline), Some(now)) if deadline <= now)
}

/// Admit a purge only from the exact retired revision after grace and revocation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures purge_snapshot_rule(revision, expected, retired, revocations_clear, grace_elapsed, result)))]
pub fn purge_snapshot_admitted(
    revision: u64,
    expected: u64,
    retired: bool,
    revocations_clear: bool,
    grace_elapsed: bool,
) -> bool {
    revision == expected && retired && revocations_clear && grace_elapsed
}

/// Allow a retired sandbox to proceed to verification of its sealed custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_custody_rule(retired, runtime_retained, home_retained, archive_holds, result)))]
pub fn retirement_custody_ready(
    retired: bool,
    runtime_retained: bool,
    home_retained: bool,
    archive_holds: bool,
) -> bool {
    retired && !runtime_retained && !home_retained && !archive_holds
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ParentFence<T> {
    Equals(T),
    Absent,
}

/// Fence the parent against every retirement field used by supplemental debt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures parent_fields_rule(claim_field, result@)))]
pub fn retirement_parent_fields(claim_field: &str) -> [&str; 5] {
    [
        "retirement_seal",
        "retirement_expected_debt_groups",
        "purge_after",
        claim_field,
        "credential_issuance_fence",
    ]
}

/// Fence on the exact observed value, including the absence of a field.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures parent_fence_rule(observed, result)))]
pub fn retirement_parent_field<T>(observed: Option<T>) -> ParentFence<T> {
    match observed {
        Some(value) => ParentFence::Equals(value),
        None => ParentFence::Absent,
    }
}

/// Require the supplemental-debt update to match exactly one checked parent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures parent_match_rule(matched, result)))]
pub fn retirement_parent_fenced(matched: u64) -> bool {
    matched == 1
}

/// Redact the two identity-bearing fields of a stored comment receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures comment_receipt_rule(author, body, removed_subject, deleted_author, result)))]
pub fn redact_comment_receipt(
    author: String,
    body: String,
    removed_subject: bool,
    deleted_author: &str,
) -> (String, String) {
    if removed_subject {
        (deleted_author.to_owned(), String::new())
    } else {
        (author, body)
    }
}

/// A deletion may run only when scheduled and free of a live lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures work_due_rule(running, ready, lease_expired, result)))]
pub fn work_due(running: bool, ready: bool, lease_expired: Option<bool>) -> bool {
    running && ready && !matches!(lease_expired, Some(false))
}

/// Every destructive effect must own the current, unexpired deletion fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_fence_rule(running, lease, requested, result)))]
pub fn live_erasure_fence(running: bool, lease: Option<(u64, bool)>, requested: u64) -> bool {
    running && matches!(lease, Some((actual, live)) if actual == requested && live)
}

/// A tombstone can replace the live identity only after a clean final scan.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completion_rule(last_step, clean_scan, retention, result)))]
pub fn completion_permitted(last_step: bool, clean_scan: Option<bool>, retention: bool) -> bool {
    last_step && clean_scan == Some(true) && retention
}

/// The timestamps and qualified duration of a completed account erasure drain.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CompletionDrain {
    pub started_at_ms: i64,
    pub deadline_at_ms: i64,
    pub deadline_reached_at_ms: i64,
    pub qualified_minimum_ms: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MIN_QUALIFIED_DRAIN_MS: i64 = 120_000;

/// Bind a decoded drain checkpoint to its actual receipt and committed observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completion_evidence_rule(expected_id, receipt_id, valid_id, valid_digest, drain, committed_ms, new_rows, result)))]
pub fn completion_evidence_matches(
    expected_id: &str,
    receipt_id: &str,
    valid_id: bool,
    valid_digest: bool,
    drain: CompletionDrain,
    committed_ms: Option<i64>,
    new_rows: u64,
) -> bool {
    receipt_id == expected_id
        && valid_id
        && valid_digest
        && drain.started_at_ms > 0
        && drain.qualified_minimum_ms >= MIN_QUALIFIED_DRAIN_MS
        && drain.deadline_at_ms.checked_sub(drain.started_at_ms) == Some(drain.qualified_minimum_ms)
        && drain.deadline_reached_at_ms >= drain.deadline_at_ms
        && matches!(committed_ms, Some(committed) if committed >= drain.deadline_reached_at_ms)
        && new_rows == 0
}

/// A stored receipt must bind the same subject at rest and in the active index.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_identity_rule(active, valid_id, valid_digest, stored_hash, active_hash, subject_hash, result)))]
pub fn receipt_identity_matches(
    active: bool,
    valid_id: bool,
    valid_digest: bool,
    stored_hash: &str,
    active_hash: Option<&str>,
    subject_hash: Option<&str>,
) -> bool {
    if !valid_id || !valid_digest {
        return false;
    }
    match (active, active_hash, subject_hash) {
        (true, Some(index), Some(subject)) => index == stored_hash && subject == stored_hash,
        (false, None, None) => true,
        _ => false,
    }
}

/// The standing index grants a live identity only with a matching subject digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures active_hash_rule(subject, index, valid_digest, result)))]
pub fn active_receipt_hash<'a>(
    subject: &'a str,
    index: &'a str,
    valid_digest: bool,
) -> Option<&'a str> {
    if valid_digest && subject == index {
        Some(index)
    } else {
        None
    }
}

/// Translate a decoded RFC3339 second into the persisted millisecond domain.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_millis_rule(seconds, result)))]
pub fn receipt_millis(seconds: u64) -> Option<i64> {
    if seconds > (i64::MAX as u64) / 1000 {
        None
    } else {
        Some((seconds * 1000) as i64)
    }
}

/// Outcome of redacting one stored reference.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Redaction {
    Unchanged,
    Deleted,
    Updated,
    Conflict,
    Waiting,
    DrainRequired,
}

/// Select the row on which content redaction is allowed to continue.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RedactionPlan {
    ReturnIdentityOutcome,
    ReloadUpdatedRow,
    UseOriginalRow,
}

/// An identity update invalidates the original content snapshot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures redaction_plan_rule(identity, result)))]
pub fn plan_reference_redaction(identity: Redaction) -> RedactionPlan {
    match identity {
        Redaction::Conflict | Redaction::Waiting => RedactionPlan::ReturnIdentityOutcome,
        Redaction::Updated => RedactionPlan::ReloadUpdatedRow,
        Redaction::Unchanged | Redaction::Deleted | Redaction::DrainRequired => {
            RedactionPlan::UseOriginalRow
        }
    }
}

/// Keep a prior identity change when content redaction finds nothing to change.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures redaction_outcome_rule(identity, content, result)))]
pub fn reference_redaction_outcome(identity: Redaction, content: Redaction) -> Redaction {
    match content {
        Redaction::Unchanged => identity,
        changed => changed,
    }
}

/// These fields are evidence of a native retirement even when a lease is absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_evidence_fields_rule(result@)))]
pub fn retirement_evidence_fields() -> [&'static str; 4] {
    [
        "retirement_seal",
        "retirement_expected_debt_groups",
        "retirement_no_effect_proofs",
        "retirement_preemption",
    ]
}

/// Refuse native retirement evidence that is unsupported by a retirement lease.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct RetirementLeaseRefused;

/// Return the exact retirement lease, allow the legacy shape, or refuse a contradiction.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_lease_rule(lease, native_evidence, retired, result)))]
pub fn select_retirement_lease<T>(
    lease: Option<(T, bool)>,
    native_evidence: [bool; 4],
    retired: bool,
) -> Result<Option<T>, RetirementLeaseRefused> {
    let has_lease = lease.is_some();
    if let Some((lease, true)) = lease {
        return Ok(Some(lease));
    }
    let [sealed, debt, no_effect, preempted] = native_evidence;
    if sealed || debt || no_effect || preempted || (has_lease && retired) {
        Err(RetirementLeaseRefused)
    } else {
        Ok(None)
    }
}

/// Admission of an account receipt revision before lease and event checks.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RevisionAdmission {
    Allowed,
    Conflict,
    Invalid,
}

/// A claim increments its fence once. Other writes carry the current fence forward.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revision_admission_rule(current_revision, expected_revision, revision, current_fence, fence, claim_due, result)))]
pub fn admit_erasure_revision(
    current_revision: u64,
    expected_revision: u64,
    revision: u64,
    current_fence: u64,
    fence: u64,
    claim_due: Option<bool>,
) -> RevisionAdmission {
    let Some(next_fence) = current_fence.checked_add(if claim_due.is_some() { 1 } else { 0 })
    else {
        return RevisionAdmission::Invalid;
    };
    if current_revision != expected_revision
        || revision <= current_revision
        || fence != next_fence
        || claim_due == Some(false)
    {
        RevisionAdmission::Conflict
    } else {
        RevisionAdmission::Allowed
    }
}

/// Reconcile a progress replay only when both durable values match.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures progress_readback_rule(revision, stored_revision, checkpoint, stored_checkpoint, result)))]
pub fn progress_readback_matches(
    revision: u64,
    stored_revision: u64,
    checkpoint: &str,
    stored_checkpoint: &str,
) -> bool {
    revision == stored_revision && checkpoint == stored_checkpoint
}

/// Reconcile a completed receipt only with its original commit time and checkpoint.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completion_readback_rule(committed_at, stored_committed_at, checkpoint, stored_checkpoint, result)))]
pub fn completion_readback_matches(
    committed_at: &str,
    stored_committed_at: &str,
    checkpoint: &str,
    stored_checkpoint: &str,
) -> bool {
    committed_at == stored_committed_at && checkpoint == stored_checkpoint
}

/// Return the successor of a known erasure stage's position in the persisted order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures next_erasure_step_rule(order@, current, result)))]
pub fn next_erasure_step<T: Copy>(order: [T; 7], current: usize) -> Option<T> {
    if current < order.len() - 1 {
        Some(order[current + 1])
    } else {
        None
    }
}

/// Delivery must be established for an enabled biller or a retained claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures usage_delivery_rule(delivered, billing_enabled, claimed, result)))]
pub fn usage_delivery_pending(
    delivered: Option<bool>,
    billing_enabled: bool,
    claimed: bool,
) -> bool {
    delivered != Some(true) && (billing_enabled || claimed)
}

/// Qualify the identity and native operation before claiming a retired purge.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retired_purge_lease_rule(retired, owner_matches, lease_matches, retirement, deadline, result)))]
pub fn retired_purge_deadline(
    retired: bool,
    owner_matches: bool,
    lease_matches: bool,
    retirement: bool,
    deadline: Option<&str>,
) -> Option<&str> {
    if retired && owner_matches && lease_matches && retirement {
        deadline
    } else {
        None
    }
}

/// A resource activity target contains a nonempty, unescaped Sandbox identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_activity_id_rule(kind, id@, result)))]
pub fn sandbox_activity_id_admitted(kind: &str, id: &[u8]) -> bool {
    if kind != "resource" || id.is_empty() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= id.len(), !id.is_empty(), kind@ == "resource"@,
            forall|i: int| 0 <= i < index ==> sandbox_id_byte(#[trigger] id@[i]),
        decreases id.len() - index
    ))]
    while index < id.len() {
        if !(id[index].is_ascii_alphanumeric() || matches!(id[index], b'_' | b'-')) {
            return false;
        }
        index += 1;
    }
    true
}

/// A retained Channel marker holds removal even when its stored value is null.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_channel_marker_rule(present@, result)))]
pub fn retained_channel_marker(present: [bool; 8]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= present.len(),
            forall|i: int| 0 <= i < index ==> !(#[trigger] present@[i]),
        decreases present.len() - index
    ))]
    while index < present.len() {
        if present[index] {
            return true;
        }
        index += 1;
    }
    false
}

/// Project the exact Channel retention fields for presence and exclusion checks.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_marker_fields_rule(result@)))]
pub fn channel_marker_fields() -> [&'static str; 8] {
    [
        "channel_creation",
        "channel_provisioning",
        "channel_home_provenance",
        "channel_home_prepare_evidence",
        "channel_retirement",
        "channel_storage_retention",
        "channel_history_seal",
        "channel_retirement_finalization",
    ]
}

/// Next qualification action for a purge candidate.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PurgeQualification {
    QualifyRetirement,
    ReadLegacyCredentialCustody,
    Blocked,
}

/// Sealed retirement uses native qualification. Legacy rows first need cleared credentials.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures purge_qualification_rule(sealed, legacy_credentials_owed, result)))]
pub fn plan_purge_qualification(
    sealed: bool,
    legacy_credentials_owed: Option<bool>,
) -> PurgeQualification {
    if sealed {
        return PurgeQualification::QualifyRetirement;
    }
    match legacy_credentials_owed {
        None => PurgeQualification::ReadLegacyCredentialCustody,
        Some(true) => PurgeQualification::Blocked,
        Some(false) => PurgeQualification::QualifyRetirement,
    }
}

/// Order late credential discovery before supplemental scheduling.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetirementCredentials {
    CheckOtherDebts,
    ReadLateKey,
    Blocked,
}

/// A pending credential can be deferred only under a positive issuance fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_credentials_rule(owed, issuance_fence, result)))]
pub fn plan_retirement_credentials(
    owed: bool,
    issuance_fence: Option<i64>,
) -> RetirementCredentials {
    if !owed {
        return RetirementCredentials::CheckOtherDebts;
    }
    if matches!(issuance_fence, Some(fence) if fence > 0) {
        RetirementCredentials::ReadLateKey
    } else {
        RetirementCredentials::Blocked
    }
}

/// The completion digest binds the versioned domain, receipt, commit time and body.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completion_digest_segments_rule(id, committed_at, evidence, result@)))]
pub fn completion_digest_segments<'a>(
    id: &'a str,
    committed_at: &'a str,
    evidence: &'a str,
) -> [&'a str; 6] {
    [
        "account-erasure-drain-completion-v1\0",
        id,
        "\0",
        committed_at,
        "\0",
        evidence,
    ]
}

/// An authenticated personal session must belong to the requester.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures erasure_owner_session_rule(requester, session_subject, result)))]
pub fn erasure_owner_session_matches(requester: &str, session_subject: Option<&str>) -> bool {
    matches!(session_subject, Some(subject) if subject == requester)
}

/// Admission before reading or creating an account deletion receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ErasureRequestAdmission {
    Allowed,
    RequiresOwnerSession,
    AcknowledgementRequired,
    InvalidIdempotencyKey,
}

/// Require owner authority, explicit acknowledgement, and a valid replay key, in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures erasure_request_admission_rule(owner, acknowledged, key_valid, result)))]
pub fn admit_erasure_request(
    owner: bool,
    acknowledged: bool,
    key_valid: bool,
) -> ErasureRequestAdmission {
    if !owner {
        ErasureRequestAdmission::RequiresOwnerSession
    } else if !acknowledged {
        ErasureRequestAdmission::AcknowledgementRequired
    } else if !key_valid {
        ErasureRequestAdmission::InvalidIdempotencyKey
    } else {
        ErasureRequestAdmission::Allowed
    }
}

/// Replay can recover a receipt even while new deletion requests are disabled.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ErasureRequestPlan<T> {
    Replay(T),
    Start,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures erasure_request_plan_rule(replay, enabled, result)))]
pub fn plan_erasure_request<T>(replay: Option<T>, enabled: bool) -> ErasureRequestPlan<T> {
    match replay {
        Some(receipt) => ErasureRequestPlan::Replay(receipt),
        None if enabled => ErasureRequestPlan::Start,
        None => ErasureRequestPlan::Unavailable,
    }
}

/// A clean final scan accounts for every residue class and the key-store timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures residue_is_zero_rule(records@, objects, homes, remaining_keys, empty_key_time, result)))]
pub fn residue_is_zero(
    records: &[u64],
    objects: u64,
    homes: usize,
    remaining_keys: u64,
    empty_key_time: Option<u64>,
) -> bool {
    if objects != 0 || homes != 0 || remaining_keys != 0 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= records.len(), objects == 0, homes == 0, remaining_keys == 0,
            forall|i: int| 0 <= i < index ==> #[trigger] records@[i] == 0,
        decreases records.len() - index
    ))]
    while index < records.len() {
        if records[index] != 0 {
            return false;
        }
        index += 1;
    }
    empty_key_time.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ErasureInventory {
    pub sandboxes: Vec<String>,
    pub workspaces: Vec<String>,
    pub worktrees: Vec<String>,
    pub agents: Vec<String>,
    pub launches: Vec<String>,
    pub bindings: Vec<String>,
    pub triggers: Vec<String>,
    pub bots: Vec<String>,
    pub documents: Vec<String>,
    pub homes: Vec<String>,
    pub pending_key_ids: Vec<String>,
    pub counts: BTreeMap<String, u64>,
}

/// Clear every captured resource and credential identity while retaining the aggregate census.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures scrub_inventory_rule(*old(inventory), *final(inventory))))]
pub fn scrub_inventory(inventory: &mut ErasureInventory) {
    inventory.sandboxes = Vec::new();
    inventory.workspaces = Vec::new();
    inventory.worktrees = Vec::new();
    inventory.agents = Vec::new();
    inventory.launches = Vec::new();
    inventory.bindings = Vec::new();
    inventory.triggers = Vec::new();
    inventory.bots = Vec::new();
    inventory.documents = Vec::new();
    inventory.homes = Vec::new();
    inventory.pending_key_ids = Vec::new();
}

/// The committed time and the two computed retention deadlines.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ErasureCompletionTimes<'a> {
    pub completed_at: &'a str,
    pub expire_at: String,
    pub reverify_at: String,
}

/// A completed receipt keeps its exact terminal dates and loses live custody.
#[allow(
    clippy::too_many_arguments,
    reason = "Borrow only the persisted fields that completion modifies"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(ensures completed_erasure_rule(
    times,
    (final(subject).is_none(), final(active_subject_hash).is_none(), final(block).is_none(), final(lease).is_none()),
    (*final(completed_at), *final(expire_at), *final(reverify_at))
)))]
pub fn completed_erasure<S, H, B, L>(
    times: ErasureCompletionTimes<'_>,
    subject: &mut Option<S>,
    active_subject_hash: &mut Option<H>,
    block: &mut Option<B>,
    lease: &mut Option<L>,
    completed_at: &mut Option<String>,
    expire_at: &mut Option<String>,
    reverify_at: &mut Option<String>,
) {
    *subject = None;
    *active_subject_hash = None;
    *block = None;
    *lease = None;
    *completed_at = Some(times.completed_at.to_owned());
    *expire_at = Some(times.expire_at);
    *reverify_at = Some(times.reverify_at);
}

/// Advance a durable revision and its audit sequence together when an event is written.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures erasure_counter_rule(
    *old(revision), *old(event_seq), audit, *final(revision), *final(event_seq), result
)))]
pub fn advance_erasure_counters(revision: &mut u64, event_seq: &mut u64, audit: bool) -> bool {
    let Some(next_event) = event_seq.checked_add(if audit { 1 } else { 0 }) else {
        return false;
    };
    let Some(next_revision) = revision.checked_add(1) else {
        return false;
    };
    *event_seq = next_event;
    *revision = next_revision;
    true
}

/// Increment the attempt once and compute the account erasure's capped retry delay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures erasure_retry_rule(attempts, result)))]
pub fn next_erasure_retry(attempts: u32) -> Option<(u32, u64)> {
    let next = attempts.checked_add(1)?;
    let exponent = next.min(8) as usize;
    let delays = [1u64, 2, 4, 8, 16, 32, 64, 128, 256];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall|n: int| 0 <= n <= 8 implies delays@[n] == #[trigger] erasure_retry_power(n) by {
            reveal_with_fuel(erasure_retry_power, 10);
            assert(n == 0 || n == 1 || n == 2 || n == 3 || n == 4 || n == 5 || n == 6 || n == 7 || n == 8);
        }
    }
    Some((next, delays[exponent]))
}

/// Apply the terminal write only after the caller has admitted completion and recorded its event.
#[allow(
    clippy::too_many_arguments,
    reason = "Borrow exactly the fields named by the tombstone frame"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(ensures tombstone_frame_rule(
    times, *old(inventory), *final(inventory), old(history)@, progress, final(history)@,
    *final(status),
    (final(subject).is_none(), final(active_hash).is_none(), final(block).is_none(), final(lease).is_none()),
    (*final(completed_at), *final(expire_at), *final(reverify_at))
)))]
pub fn write_erasure_tombstone<S, B, L, P>(
    times: ErasureCompletionTimes<'_>,
    inventory: &mut ErasureInventory,
    history: &mut Vec<P>,
    progress: P,
    status: &mut AccountDeletionStatus,
    subject: &mut Option<S>,
    active_hash: &mut Option<String>,
    block: &mut Option<B>,
    lease: &mut Option<L>,
    completed_at: &mut Option<String>,
    expire_at: &mut Option<String>,
    reverify_at: &mut Option<String>,
) {
    append_completed_step(history, progress);
    scrub_inventory(inventory);
    *status = AccountDeletionStatus::Completed;
    completed_erasure(
        times,
        subject,
        active_hash,
        block,
        lease,
        completed_at,
        expire_at,
        reverify_at,
    );
}
