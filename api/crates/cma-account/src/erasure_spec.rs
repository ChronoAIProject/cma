verus! {

pub open spec fn protection_rule(organization_sandbox: bool, protected_link: bool, result: bool) -> bool {
    !result <==> !organization_sandbox && !protected_link
}

pub open spec fn billing_rule(pending: bool, windows: usize, result: bool) -> bool {
    !result <==> !pending && windows == 0
}

pub open spec fn grace_rule(purge_after_ms: Option<i64>, observed_ms: Option<i64>, result: bool) -> bool {
    !result <==> purge_after_ms.is_none() || observed_ms.is_none() || observed_ms->Some_0 < purge_after_ms->Some_0
}

pub open spec fn purge_snapshot_rule(revision: u64, expected: u64, retired: bool, revocations_clear: bool, grace_elapsed: bool, result: bool) -> bool {
    let invalid = revision != expected || !retired || !revocations_clear || !grace_elapsed;
    !result <==> invalid
}

pub open spec fn retirement_custody_rule(retired: bool, runtime_retained: bool, home_retained: bool, archive_holds: bool, result: bool) -> bool {
    !result <==> !retired || runtime_retained || home_retained || archive_holds
}

pub open spec fn parent_fence_rule<T>(observed: Option<T>, result: ParentFence<T>) -> bool {
    match result {
        ParentFence::Absent => observed.is_none(),
        ParentFence::Equals(value) => observed == Some(value),
    }
}

pub open spec fn parent_fields_rule(claim_field: &str, result: Seq<&str>) -> bool {
    result =~= seq!["retirement_seal", "retirement_expected_debt_groups", "purge_after", claim_field, "credential_issuance_fence"]
}

pub open spec fn parent_match_rule(matched: u64, result: bool) -> bool {
    !result <==> matched == 0 || matched > 1
}

pub open spec fn comment_receipt_rule(author: String, body: String, removed_subject: bool, deleted_author: &str, result: (String, String)) -> bool {
    &&& (removed_subject ==> result.0@ == deleted_author@ && result.1@.len() == 0)
    &&& (!removed_subject ==> result == (author, body))
}


pub open spec fn work_due_rule(running: bool, ready: bool, lease_expired: Option<bool>, result: bool) -> bool {
    !result == (!running || !ready || lease_expired == Some(false))
}

pub open spec fn live_fence_rule(running: bool, lease: Option<(u64, bool)>, requested: u64, result: bool) -> bool {
    result == (running && lease == Some((requested, true)))
}

pub open spec fn completion_rule(last_step: bool, clean_scan: Option<bool>, retention: bool, result: bool) -> bool {
    !result == (!last_step || !retention || clean_scan.is_none() || !clean_scan->Some_0)
}

pub open spec fn completion_evidence_rule(expected_id: &str, receipt_id: &str, valid_id: bool, valid_digest: bool, drain: CompletionDrain, committed_ms: Option<i64>, new_rows: u64, result: bool) -> bool {
    result <==>
        receipt_id@ == expected_id@
        && valid_id && valid_digest
        && 0 < drain.started_at_ms <= drain.deadline_at_ms <= drain.deadline_reached_at_ms
        && drain.qualified_minimum_ms >= 120_000
        && drain.deadline_at_ms as int == drain.started_at_ms as int + drain.qualified_minimum_ms as int
        && committed_ms.is_some() && drain.deadline_reached_at_ms <= committed_ms->Some_0
        && new_rows == 0
}

pub open spec fn receipt_identity_rule(active: bool, valid_id: bool, valid_digest: bool, stored_hash: &str, active_hash: Option<&str>, subject_hash: Option<&str>, result: bool) -> bool {
    result <==> valid_id && valid_digest
        && (active <==> active_hash.is_some())
        && (active <==> subject_hash.is_some())
        && (active ==> active_hash->Some_0@ == stored_hash@ && subject_hash->Some_0@ == stored_hash@)
}

pub open spec fn active_hash_rule(subject: &str, index: &str, valid_digest: bool, result: Option<&str>) -> bool {
    &&& (result.is_some() <==> valid_digest && subject@ == index@)
    &&& (result.is_some() ==> result->Some_0@ == index@)
}

pub open spec fn receipt_millis_rule(seconds: u64, result: Option<i64>) -> bool {
    let millis = seconds as int * 1_000;
    match result {
        Some(value) => value as int == millis,
        None => millis > i64::MAX,
    }
}

pub open spec fn redaction_plan_rule(identity: Redaction, result: RedactionPlan) -> bool {
    &&& (result == RedactionPlan::ReloadUpdatedRow <==> identity == Redaction::Updated)
    &&& (result == RedactionPlan::ReturnIdentityOutcome <==>
        identity == Redaction::Conflict || identity == Redaction::Waiting)
}

pub open spec fn redaction_outcome_rule(identity: Redaction, content: Redaction, result: Redaction) -> bool {
    &&& (content == Redaction::Unchanged ==> result == identity)
    &&& (content != Redaction::Unchanged ==> result == content)
}

pub open spec fn retirement_evidence_fields_rule(result: Seq<&str>) -> bool {
    result =~= seq!["retirement_seal", "retirement_expected_debt_groups", "retirement_no_effect_proofs", "retirement_preemption"]
}

pub open spec fn retirement_lease_rule<T>(lease: Option<(T, bool)>, native_evidence: [bool; 4], retired: bool, result: Result<Option<T>, RetirementLeaseRefused>) -> bool {
    let retirement = lease.is_some() && lease->Some_0.1;
    let contradicts_legacy = native_evidence@.contains(true) || (lease.is_some() && retired);
    &&& match result {
        Ok(Some(retained)) => retirement && retained == lease->Some_0.0,
        Ok(None) => !retirement && !contradicts_legacy,
        Err(_) => !retirement && contradicts_legacy,
    }
}

pub open spec fn revision_admission_rule(current_revision: u64, expected_revision: u64, revision: u64, current_fence: u64, fence: u64, claim_due: Option<bool>, result: RevisionAdmission) -> bool {
    let exhausted = claim_due.is_some() && current_fence == u64::MAX;
    let next = current_fence as int + if claim_due.is_some() { 1int } else { 0int };
    &&& (result == RevisionAdmission::Invalid <==> exhausted)
    &&& (result == RevisionAdmission::Allowed <==>
        expected_revision == current_revision && revision > current_revision
        && fence as int == next && claim_due != Some(false))
}

pub open spec fn progress_readback_rule(revision: u64, stored_revision: u64, checkpoint: &str, stored_checkpoint: &str, result: bool) -> bool {
    result <==> (stored_revision, stored_checkpoint@) == (revision, checkpoint@)
}

pub open spec fn completion_readback_rule(committed_at: &str, stored_committed_at: &str, checkpoint: &str, stored_checkpoint: &str, result: bool) -> bool {
    result <==> (stored_committed_at@, stored_checkpoint@) == (committed_at@, checkpoint@)
}

pub open spec fn next_erasure_step_rule<T>(order: Seq<T>, current: usize, result: Option<T>) -> bool {
    &&& (result.is_none() <==> current as int + 1 >= order.len())
    &&& (result.is_some() ==> result->Some_0 == order[current as int + 1])
}

pub open spec fn usage_delivery_rule(delivered: Option<bool>, billing_enabled: bool, claimed: bool, result: bool) -> bool {
    !result <==> delivered == Some(true) || (!billing_enabled && !claimed)
}

pub open spec fn retired_purge_lease_rule(retired: bool, owner_matches: bool, lease_matches: bool, retirement: bool, deadline: Option<&str>, result: Option<&str>) -> bool {
    &&& (result.is_none() <==> !retired || !owner_matches || !lease_matches || !retirement || deadline.is_none())
    &&& (result.is_some() ==> result == deadline)
}

pub open spec fn sandbox_id_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 45 || byte == 95
}

pub open spec fn sandbox_activity_id_rule(kind: &str, id: Seq<u8>, result: bool) -> bool {
    result <==> kind@ == "resource"@ && id.len() > 0
        && (forall|i: int| 0 <= i < id.len() ==> sandbox_id_byte(#[trigger] id[i]))
}

pub open spec fn retained_channel_marker_rule(present: Seq<bool>, result: bool) -> bool {
    result <==> present.contains(true)
}

pub open spec fn channel_marker_fields_rule(result: Seq<&str>) -> bool {
    result =~= seq![
        "channel_creation", "channel_provisioning", "channel_home_provenance",
        "channel_home_prepare_evidence", "channel_retirement", "channel_storage_retention",
        "channel_history_seal", "channel_retirement_finalization"
    ]
}

pub open spec fn purge_qualification_rule(sealed: bool, legacy_credentials_owed: Option<bool>, result: PurgeQualification) -> bool {
    &&& (result == PurgeQualification::ReadLegacyCredentialCustody <==> !sealed && legacy_credentials_owed.is_none())
    &&& (result == PurgeQualification::Blocked <==> !sealed && legacy_credentials_owed == Some(true))
}

pub open spec fn retirement_credentials_rule(owed: bool, issuance_fence: Option<i64>, result: RetirementCredentials) -> bool {
    &&& (result == RetirementCredentials::CheckOtherDebts <==> !owed)
    &&& (result == RetirementCredentials::ReadLateKey <==> owed && issuance_fence.is_some() && issuance_fence->Some_0 > 0)
}

pub open spec fn completion_digest_segments_rule(id: &str, committed_at: &str, evidence: &str, result: Seq<&str>) -> bool {
    result =~= seq!["account-erasure-drain-completion-v1\0", id, "\0", committed_at, "\0", evidence]
}

pub open spec fn erasure_owner_session_rule(requester: &str, session_subject: Option<&str>, result: bool) -> bool {
    result <==> session_subject.is_some() && session_subject->Some_0@ == requester@
}

pub open spec fn erasure_request_admission_rule(owner: bool, acknowledged: bool, key_valid: bool, result: ErasureRequestAdmission) -> bool {
    &&& (result == ErasureRequestAdmission::RequiresOwnerSession <==> !owner)
    &&& (result == ErasureRequestAdmission::AcknowledgementRequired <==> owner && !acknowledged)
    &&& (result == ErasureRequestAdmission::InvalidIdempotencyKey <==> owner && acknowledged && !key_valid)
}

pub open spec fn erasure_request_plan_rule<T>(replay: Option<T>, enabled: bool, result: ErasureRequestPlan<T>) -> bool {
    match result {
        ErasureRequestPlan::Replay(receipt) => replay == Some(receipt),
        ErasureRequestPlan::Start => replay.is_none() && enabled,
        ErasureRequestPlan::Unavailable => replay.is_none() && !enabled,
    }
}

pub open spec fn residue_is_zero_rule(records: Seq<u64>, objects: u64, homes: usize, remaining_keys: u64, empty_key_time: Option<u64>, result: bool) -> bool {
    !result <==> objects != 0 || homes != 0 || remaining_keys != 0 || empty_key_time.is_none()
        || (exists|i: int| 0 <= i < records.len() && #[trigger] records[i] > 0)
}

pub open spec fn scrub_inventory_rule(before: ErasureInventory, after: ErasureInventory) -> bool {
    &&& after.counts == before.counts
    &&& after.sandboxes@.len() == 0
    &&& after.workspaces@.len() == 0
    &&& after.worktrees@.len() == 0
    &&& after.agents@.len() == 0
    &&& after.launches@.len() == 0
    &&& after.bindings@.len() == 0
    &&& after.triggers@.len() == 0
    &&& after.bots@.len() == 0
    &&& after.documents@.len() == 0
    &&& after.homes@.len() == 0
    &&& after.pending_key_ids@.len() == 0
}

pub open spec fn completed_erasure_rule(
    times: ErasureCompletionTimes<'_>,
    cleared: (bool, bool, bool, bool),
    stored: (Option<String>, Option<String>, Option<String>),
) -> bool {
    &&& cleared == (true, true, true, true)
    &&& stored.0.is_some() && stored.0->Some_0@ == times.completed_at@
    &&& stored.1 == Some(times.expire_at)
    &&& stored.2 == Some(times.reverify_at)
}

pub open spec fn erasure_counter_rule(old_revision: u64, old_event: u64, audit: bool, revision: u64, event: u64, result: bool) -> bool {
    &&& (result <==> old_revision < u64::MAX && (!audit || old_event < u64::MAX))
    &&& (result ==> revision as int == old_revision as int + 1
        && event as int == old_event as int + if audit { 1int } else { 0int })
    &&& (!result ==> (revision, event) == (old_revision, old_event))
}

pub open spec fn erasure_retry_power(n: int) -> int
    decreases if n < 0 { 0 } else { n }
{
    if n <= 0 { 1 } else { 2 * erasure_retry_power(n-1) }
}

pub open spec fn erasure_retry_rule(attempts: u32, result: Option<(u32, u64)>) -> bool {
    &&& (result.is_none() <==> attempts == u32::MAX)
    &&& (result.is_some() ==> {
        let (next, delay) = result->Some_0;
        let power = if next > 8 { 8int } else { next as int };
        next as int == attempts as int + 1 && delay as int == erasure_retry_power(power)
    })
}

pub open spec fn tombstone_frame_rule<P>(
    times: ErasureCompletionTimes<'_>,
    old_inventory: ErasureInventory,
    inventory: ErasureInventory,
    previous_history: Seq<P>,
    progress: P,
    history: Seq<P>,
    status: AccountDeletionStatus,
    cleared: (bool, bool, bool, bool),
    dates: (Option<String>, Option<String>, Option<String>),
) -> bool {
    &&& status == AccountDeletionStatus::Completed
    &&& scrub_inventory_rule(old_inventory, inventory)
    &&& crate::work_policy::completed_history_rule(previous_history, progress, history)
    &&& completed_erasure_rule(times, cleared, dates)
}

}
