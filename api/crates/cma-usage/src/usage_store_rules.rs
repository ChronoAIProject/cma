//! Check the decoded usage record against its stored query and write authority.
use cma_kit_mongo::transactions::CommitResolution;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("usage_store_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StateQueryIdentity<'a> {
    pub id: Option<&'a str>,
    pub owner: Option<&'a str>,
    pub revision: Option<i64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures usage_state_identity_rule(stored, decoded, matches)))]
pub fn usage_state_matches(stored: &StateQueryIdentity<'_>, decoded: (&str, &str, i64)) -> bool {
    stored.id == Some(decoded.0)
        && stored.owner == Some(decoded.1)
        && stored.revision == Some(decoded.2)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct EventQueryIdentity<'a> {
    pub key: Option<&'a str>,
    pub sandbox: Option<&'a str>,
    pub owner: Option<&'a str>,
    pub revision: Option<i64>,
    pub start: Option<i64>,
    pub end: Option<i64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DecodedEventQuery<'a> {
    pub key: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub revision: i64,
    pub start: i64,
    pub end: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures usage_event_identity_rule(stored, decoded, matches)))]
pub fn usage_event_matches(
    stored: &EventQueryIdentity<'_>,
    decoded: &DecodedEventQuery<'_>,
) -> bool {
    stored.key == Some(decoded.key)
        && stored.sandbox == Some(decoded.sandbox)
        && stored.owner == Some(decoded.owner)
        && stored.revision == Some(decoded.revision)
        && stored.start == Some(decoded.start)
        && stored.end == Some(decoded.end)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct UsageStateRecord<'a> {
    pub id: &'a str,
    pub owner: &'a str,
    pub revision: i64,
    pub schema: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures usage_state_record_plan_rule(id, owner, revision, version, &plan)))]
pub fn usage_state_record_plan<'a>(
    id: &'a str,
    owner: &'a str,
    revision: i64,
    version: i64,
) -> UsageStateRecord<'a> {
    UsageStateRecord {
        id,
        owner,
        revision,
        schema: version,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct UsageEventRecord<'a> {
    pub query: DecodedEventQuery<'a>,
    pub schema: i64,
    pub delivered: bool,
    pub retry_at: i64,
    pub lease_until: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures usage_event_record_plan_rule(query, version, &plan)))]
pub fn usage_event_record_plan(query: DecodedEventQuery<'_>, version: i64) -> UsageEventRecord<'_> {
    UsageEventRecord {
        query,
        schema: version,
        delivered: false,
        retry_at: 0,
        lease_until: 0,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct UsageIndexLayout {
    pub state: [&'static str; 2],
    pub ledger: [&'static str; 2],
    pub owner: [&'static str; 2],
    pub delivery: [&'static str; 4],
    pub direction: i32,
}

#[cfg_attr(verus_keep_ghost, verus_spec(layout => ensures usage_index_layout_rule(&layout)))]
pub fn usage_index_layout() -> UsageIndexLayout {
    UsageIndexLayout {
        state: ["owner", "_id"],
        ledger: ["sandbox_id", "revision"],
        owner: ["owner", "ended_at"],
        delivery: ["billing_delivered", "billing_retry_at", "ended_at", "_id"],
        direction: 1,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures usage_expected_source_rule(sequence, expected_revision, observed_revision, source)))]
pub fn usage_expected_source(
    sequence: u64,
    expected_revision: Option<u64>,
    observed_revision: u64,
) -> (u64, u64) {
    (
        sequence.saturating_sub(1),
        expected_revision.unwrap_or(observed_revision),
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(needs => ensures usage_rebaseline_rule(previous, expected, needs)))]
pub fn usage_needs_rebaseline(previous: Option<(u64, u64)>, expected: (u64, u64)) -> bool {
    match previous {
        Some((source_sequence, source_revision)) => {
            source_sequence != expected.0 || source_revision != expected.1
        }
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures usage_parent_matches_rule(stored, original, matches)))]
pub fn usage_parent_matches(stored: (&str, u64), original: (&str, u64)) -> bool {
    stored.0 == original.0 && stored.1 == original.1
}

#[cfg_attr(verus_keep_ghost, verus_spec(applied => ensures usage_replace_count_rule(matches, applied)))]
pub fn usage_replace_applied(matches: u64) -> bool {
    matches == 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum UsageRecordMode {
    Lifecycle,
    Checkpoint,
    FundedCheckpoint,
    CaptureCheckpoint,
}

#[cfg_attr(verus_keep_ghost, verus_spec(mode => ensures usage_legacy_mode_rule(checkpoint, mode)))]
pub fn usage_legacy_mode(checkpoint: bool) -> UsageRecordMode {
    if checkpoint {
        UsageRecordMode::Checkpoint
    } else {
        UsageRecordMode::Lifecycle
    }
}

/// A configured capture port takes precedence over funded metering.
#[cfg_attr(verus_keep_ghost, verus_spec(mode => ensures usage_checkpoint_mode_rule(capture, funded, mode)))]
pub fn usage_checkpoint_mode(capture: bool, funded: bool) -> UsageRecordMode {
    if capture {
        UsageRecordMode::CaptureCheckpoint
    } else if funded {
        UsageRecordMode::FundedCheckpoint
    } else {
        UsageRecordMode::Checkpoint
    }
}

impl From<bool> for UsageRecordMode {
    // formal: core — Use the proved legacy bool-to-observation mapping. | usage_legacy_mode
    fn from(checkpoint: bool) -> Self {
        usage_legacy_mode(checkpoint)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum UsageEventTag {
    AccessRevision,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LifecycleDecoder {
    Ordinary,
    AccessGrant,
}

#[cfg_attr(verus_keep_ghost, verus_spec(decoder => ensures usage_lifecycle_admission_rule(access_only, tag, decoder)))]
pub fn usage_lifecycle_admission(
    access_only: bool,
    tag: UsageEventTag,
) -> Option<LifecycleDecoder> {
    if !access_only {
        return Some(LifecycleDecoder::Ordinary);
    }
    match tag {
        UsageEventTag::AccessRevision => Some(LifecycleDecoder::AccessGrant),
        UsageEventTag::Other => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum UsageObservationAction {
    Standard { checkpoint: bool },
    Funded,
    Capture,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures usage_observation_action_rule(mode, &action)))]
pub fn usage_observation_action(mode: UsageRecordMode) -> UsageObservationAction {
    match mode {
        UsageRecordMode::Lifecycle => UsageObservationAction::Standard { checkpoint: false },
        UsageRecordMode::Checkpoint => UsageObservationAction::Standard { checkpoint: true },
        UsageRecordMode::FundedCheckpoint => UsageObservationAction::Funded,
        UsageRecordMode::CaptureCheckpoint => UsageObservationAction::Capture,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum UsagePrior<T> {
    Read,
    Supplied(Option<T>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures usage_prior_rule(prefetched, result)))]
pub fn usage_prior<T>(prefetched: Option<Option<T>>) -> UsagePrior<T> {
    match prefetched {
        None => UsagePrior::Read,
        Some(current) => UsagePrior::Supplied(current),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum UsageStateFence<'a> {
    Insert,
    Replace {
        id: &'a str,
        owner: &'a str,
        revision: u64,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures usage_state_fence_rule(id, owner, previous_revision, &fence)))]
pub fn usage_state_fence<'a>(
    id: &'a str,
    owner: &'a str,
    previous_revision: Option<u64>,
) -> UsageStateFence<'a> {
    match previous_revision {
        None => UsageStateFence::Insert,
        Some(revision) => UsageStateFence::Replace {
            id,
            owner,
            revision,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum UsageBatchWrite {
    None,
    Single,
    Multiple { ordered: bool },
}

#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures usage_batch_write_rule(count, &write)))]
pub fn usage_batch_write(count: usize) -> UsageBatchWrite {
    match count {
        0 => UsageBatchWrite::None,
        1 => UsageBatchWrite::Single,
        _ => UsageBatchWrite::Multiple { ordered: true },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(observe => ensures usage_saved_revision_rule(saved, expected, observe)))]
pub fn usage_saved_revision(saved: u64, expected: u64) -> bool {
    saved != expected
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures usage_save_expected_revision_rule(stored, expected, matches)))]
pub fn usage_save_expected_revision(stored: Option<i64>, expected: i64) -> bool {
    stored == Some(expected)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SavedUsageParent<'a> {
    pub revision: u64,
    pub owner: &'a str,
    pub created_at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures usage_saved_parent_rule(expected, persisted, matches)))]
pub fn usage_saved_parent(
    expected: &SavedUsageParent<'_>,
    persisted: &SavedUsageParent<'_>,
) -> bool {
    expected.revision == persisted.revision
        && expected.owner == persisted.owner
        && expected.created_at == persisted.created_at
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum UsageSaveStage {
    Open,
    Apply,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct UsageSaveDisposition {
    pub retry: bool,
    pub abort: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(disposition => ensures usage_save_disposition_rule(stage, retryable, &disposition)))]
pub fn usage_save_disposition(stage: UsageSaveStage, retryable: bool) -> UsageSaveDisposition {
    UsageSaveDisposition {
        retry: retryable,
        abort: matches!(stage, UsageSaveStage::Apply),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum UsageCommitAction<E> {
    ReturnSuccess,
    Retry,
    ReturnError(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures usage_save_commit_rule(observed, &action)))]
pub fn usage_save_commit<E>(observed: CommitResolution<E>) -> UsageCommitAction<E> {
    match observed {
        CommitResolution::Committed => UsageCommitAction::ReturnSuccess,
        CommitResolution::Retry(_) => UsageCommitAction::Retry,
        CommitResolution::Unknown(error) | CommitResolution::Failed(error) => {
            UsageCommitAction::ReturnError(error)
        }
    }
}
