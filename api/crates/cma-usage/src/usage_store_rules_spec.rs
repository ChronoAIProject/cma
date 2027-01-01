verus! {

pub open spec fn query_text(value: Option<&str>) -> Option<Seq<char>> {
    match value {
        Some(text) => Some(text@),
        None => None,
    }
}

pub open spec fn usage_state_identity_rule(
    stored: &StateQueryIdentity<'_>, decoded: (&str, &str, i64), matches: bool,
) -> bool {
    matches <==> (query_text(stored.id), query_text(stored.owner), stored.revision)
        == (Some(decoded.0@), Some(decoded.1@), Some(decoded.2))
}

pub open spec fn usage_event_identity_rule(
    stored: &EventQueryIdentity<'_>, decoded: &DecodedEventQuery<'_>, matches: bool,
) -> bool {
    let names = (query_text(stored.key), query_text(stored.sandbox), query_text(stored.owner));
    let signed = (stored.revision, stored.start, stored.end);
    matches <==> names == (Some(decoded.key@), Some(decoded.sandbox@), Some(decoded.owner@))
        && signed == (Some(decoded.revision), Some(decoded.start), Some(decoded.end))
}

pub open spec fn usage_state_record_plan_rule(id: &str, owner: &str, revision: i64, version: i64, plan: &UsageStateRecord<'_>) -> bool {
    &&& plan.id@ == id@ && plan.owner@ == owner@
    &&& plan.revision == revision && plan.schema == version
}

pub open spec fn usage_event_record_plan_rule(query: DecodedEventQuery<'_>, version: i64, plan: &UsageEventRecord<'_>) -> bool {
    &&& plan.query == query
    &&& plan.schema == version
    &&& !plan.delivered && plan.retry_at == 0 && plan.lease_until == 0
}

pub open spec fn usage_index_layout_rule(layout: &UsageIndexLayout) -> bool {
    &&& layout.state@[0]@ == "owner"@ && layout.state@[1]@ == "_id"@
    &&& layout.ledger@[0]@ == "sandbox_id"@ && layout.ledger@[1]@ == "revision"@
    &&& layout.owner@[0]@ == "owner"@ && layout.owner@[1]@ == "ended_at"@
    &&& layout.delivery@[0]@ == "billing_delivered"@ && layout.delivery@[1]@ == "billing_retry_at"@
    &&& layout.delivery@[2]@ == "ended_at"@ && layout.delivery@[3]@ == "_id"@
    &&& layout.direction == 1
}

pub open spec fn usage_expected_source_rule(
    seq: u64, expected: Option<u64>, observed: u64, source: (u64, u64),
) -> bool {
    &&& source.0 == if seq == 0 { 0int } else { seq - 1 }
    &&& expected matches Some(revision) ==> source.1 == revision
    &&& expected.is_none() ==> source.1 == observed
}

pub open spec fn usage_rebaseline_rule(
    previous: Option<(u64, u64)>, expected: (u64, u64), needs: bool,
) -> bool {
    needs <==> previous.is_some() && previous != Some(expected)
}

pub open spec fn usage_parent_matches_rule(stored: (&str, u64), original: (&str, u64), matches: bool) -> bool {
    matches <==> stored.0@ == original.0@ && stored.1 == original.1
}

pub open spec fn usage_replace_count_rule(matches: u64, applied: bool) -> bool {
    applied <==> matches == 1
}

pub open spec fn usage_checkpoint_mode_rule(capture: bool, funded: bool, mode: UsageRecordMode) -> bool {
    match mode {
        UsageRecordMode::CaptureCheckpoint => capture,
        UsageRecordMode::FundedCheckpoint => !capture && funded,
        UsageRecordMode::Checkpoint => !capture && !funded,
        UsageRecordMode::Lifecycle => false,
    }
}

pub open spec fn usage_legacy_mode_rule(checkpoint: bool, mode: UsageRecordMode) -> bool {
    &&& checkpoint <==> mode is Checkpoint
    &&& !checkpoint <==> mode is Lifecycle
}

pub open spec fn usage_lifecycle_admission_rule(access_only: bool, tag: UsageEventTag, decoder: Option<LifecycleDecoder>) -> bool {
    &&& (decoder matches Some(LifecycleDecoder::Ordinary)) <==> !access_only
    &&& (decoder matches Some(LifecycleDecoder::AccessGrant)) <==> (access_only && tag is AccessRevision)
    &&& decoder.is_none() <==> (access_only && tag is Other)
}

pub open spec fn usage_observation_action_rule(mode: UsageRecordMode, action: &UsageObservationAction) -> bool {
    &&& (*action is Funded) <==> mode is FundedCheckpoint
    &&& (*action is Capture) <==> mode is CaptureCheckpoint
    &&& (*action matches UsageObservationAction::Standard { checkpoint: true }) <==> mode is Checkpoint
    &&& (*action matches UsageObservationAction::Standard { checkpoint: false }) <==> mode is Lifecycle
}

pub open spec fn usage_prior_rule<T>(prefetched: Option<Option<T>>, result: UsagePrior<T>) -> bool {
    &&& (result is Read) <==> prefetched.is_none()
    &&& result matches UsagePrior::Supplied(current) ==> prefetched == Some(current)
}

pub open spec fn usage_state_fence_rule(id: &str, owner: &str, previous_revision: Option<u64>, fence: &UsageStateFence<'_>) -> bool {
    &&& (*fence is Insert) <==> previous_revision.is_none()
    &&& *fence matches UsageStateFence::Replace { id: stored_id, owner: stored_owner, revision }
        ==> stored_id@ == id@ && stored_owner@ == owner@ && previous_revision == Some(revision)
}

pub open spec fn usage_batch_write_rule(count: usize, write: &UsageBatchWrite) -> bool {
    &&& (*write is None) <==> count == 0
    &&& (*write is Single) <==> count == 1
    &&& (*write matches UsageBatchWrite::Multiple { ordered: true }) <==> count > 1
}

pub open spec fn usage_saved_revision_rule(saved: u64, expected: u64, observe: bool) -> bool {
    observe <==> saved != expected
}

pub open spec fn usage_save_expected_revision_rule(stored: Option<i64>, expected: i64, matches: bool) -> bool {
    matches <==> stored == Some(expected)
}

pub open spec fn usage_saved_parent_rule(expected: &SavedUsageParent<'_>, persisted: &SavedUsageParent<'_>, matches: bool) -> bool {
    matches <==> persisted.revision == expected.revision && persisted.owner@ == expected.owner@ && persisted.created_at@ == expected.created_at@
}

pub open spec fn usage_save_disposition_rule(stage: UsageSaveStage, retryable: bool, disposition: &UsageSaveDisposition) -> bool {
    &&& disposition.retry == retryable
    &&& disposition.abort <==> stage is Apply
}

pub open spec fn usage_save_commit_rule<E>(observed: CommitResolution<E>, action: &UsageCommitAction<E>) -> bool {
    &&& (*action is ReturnSuccess) <==> observed is Committed
    &&& (*action is Retry) <==> observed is Retry
    &&& observed matches CommitResolution::Unknown(error) ==> *action == UsageCommitAction::ReturnError(error)
    &&& observed matches CommitResolution::Failed(error) ==> *action == UsageCommitAction::ReturnError(error)
}

}
