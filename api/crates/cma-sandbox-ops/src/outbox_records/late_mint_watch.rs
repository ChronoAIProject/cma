//! The stored late mint watch: its types, its readers and the checks of its evidence.

use bson::{doc, Bson, Document};
use cma_core_store::outbox_debt_storage::WriterError;
use cma_types::SubjectId;
use serde::{Deserialize, Serialize};

use super::fields::{integer, optional_integer, string};
use super::identity::{nonempty, MintIdentityStorageExt};
use crate::outbox_finality_rules::{revoked_watch_time, WatchTargetEvidence};
use crate::outbox_home_rules::home_evidence_id_fits;
use crate::outbox_late_mint_watch_rules::{
    any_target_exhausted, closed_watch, new_watch_times, revoked_keys_agree, watch_claim_lease,
    stored_watch_end, target_was_exhausted, watch_has_targets, watch_is_active, watch_revision,
    EndedTarget, EndedWatch, StoredWatchEnd, WatchEnd, WatchRevision,
};
use crate::outbox_record_rules::identities_valid;
use crate::outbox_rules::AttemptError;
use crate::outbox_shared_values::PreparedMintIdentity;

pub use crate::outbox_late_mint_state::{LateMintTargetStatus, LateMintWatchTargetState};

/// The field of a settled debt that holds its watch.
pub const LATE_MINT_WATCH_FIELD: &str = "late_mint_watch";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LateMintWatchTarget {
    pub mint_op_id: String,
    pub provider_identity: String,
    pub request_digest: String,
}

impl LateMintWatchTarget {
    // formal: core — Name the mint, then check its provider and its request digest. | rules::history_digest_valid
    pub fn validate(&self) -> Result<(), WriterError> {
        nonempty(&self.mint_op_id)?;
        PreparedMintIdentity {
            provider_identity: self.provider_identity.clone(),
            request_digest: self.request_digest.clone(),
        }
        .validate()
    }
}

// formal: no decision — Build the original watch state, with no prior key evidence.
fn state_from_target(target: &LateMintWatchTarget) -> LateMintWatchTargetState {
    LateMintWatchTargetState {
        mint_op_id: target.mint_op_id.clone(),
        provider_identity: target.provider_identity.clone(),
        request_digest: target.request_digest.clone(),
        status: LateMintTargetStatus::Active,
        observed_key_ids: Vec::new(),
        revoked_key_ids: Vec::new(),
    }
}

// formal: core — Name the target, then check its identity, all its keys and its evidence in this order. | outbox_late_mint_state::LateMintWatchTargetState::evidence
fn validate_target_state(target: &LateMintWatchTargetState) -> Result<(), WriterError> {
    nonempty(&target.mint_op_id)?;
    PreparedMintIdentity {
        provider_identity: target.provider_identity.clone(),
        request_digest: target.request_digest.clone(),
    }
    .validate()?;
    let keys: Vec<&str> = target
        .observed_key_ids
        .iter()
        .chain(&target.revoked_key_ids)
        .map(String::as_str)
        .collect();
    if !identities_valid(&keys) {
        return Err(WriterError::Invalid("empty or malformed identity"));
    }
    match target.evidence() {
        WatchTargetEvidence::Open | WatchTargetEvidence::Closed => Ok(()),
        WatchTargetEvidence::OutstandingKeys => {
            Err(WriterError::Invalid("closed target retains observed keys"))
        }
        WatchTargetEvidence::MissingRevokedKeys => {
            Err(WriterError::Invalid("revoked target missing key ids"))
        }
        WatchTargetEvidence::ExhaustedWithKeys => Err(WriterError::Invalid(
            "exhausted target retains revoked keys",
        )),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LateMintWatchHandoff {
    pub targets: Vec<LateMintWatchTarget>,
    pub initial_delay_ms: i64,
    pub horizon_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LateMintWatchCandidate {
    pub debt_key: String,
    pub sandbox_id: String,
    pub owner_id: SubjectId,
    pub shard_id: u16,
    pub targets: Vec<LateMintWatchTargetState>,
    pub next_patrol_at_ms: i64,
    pub expires_at_ms: i64,
    pub attempts: u64,
    pub claim_revision: Option<u64>,
    /// The claim and its revision as they are stored, for the exact comparison of the next claim.
    pub stored_claim: Option<Bson>,
    pub stored_claim_revision: Option<Bson>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LateMintWatchClaim {
    pub debt_key: String,
    pub member: String,
    pub revision: u64,
    pub lease_until_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LateMintWatchOutcome {
    Revoked {
        targets: Vec<LateMintWatchTargetState>,
        revoked_keys: Vec<String>,
    },
    Reschedule {
        /// `Some(targets)` replaces stored targets with the updated in-memory
        /// state; `None` preserves any checkpointed targets already persisted
        /// under the active claim (e.g. when the outer patrol timeout fires).
        targets: Option<Vec<LateMintWatchTargetState>>,
        next_patrol_at_ms: i64,
        last_error: Option<AttemptError>,
    },
    Exhausted {
        targets: Vec<LateMintWatchTargetState>,
    },
}

// formal: core — Name the evidence and add the watch of a settlement that hands one over. | outbox_home_rules::home_evidence_id_fits
pub fn settled_with_watch_fields(
    evidence_id: &str,
    watch: Option<&LateMintWatchHandoff>,
    now_ms: i64,
) -> Result<Document, WriterError> {
    nonempty(evidence_id)?;
    if !home_evidence_id_fits(evidence_id) {
        return Err(WriterError::Invalid("settlement evidence id"));
    }
    let mut fields = doc! {"settlement": {"at_ms": now_ms, "evidence_id": evidence_id}};
    if let Some(handoff) = watch {
        fields.insert(
            LATE_MINT_WATCH_FIELD,
            encode_initial_watch(handoff, now_ms)?,
        );
    }
    Ok(fields)
}

// formal: core — Ask for the two times first, then check and store every target. | outbox_late_mint_watch_rules::new_watch_times
pub fn encode_initial_watch(
    handoff: &LateMintWatchHandoff,
    settled_at_ms: i64,
) -> Result<Document, WriterError> {
    let times = new_watch_times(
        handoff.targets.len(),
        settled_at_ms,
        handoff.initial_delay_ms,
        handoff.horizon_ms,
    )
    .ok_or(WriterError::Invalid("late mint watch handoff"))?;
    let mut states = Vec::with_capacity(handoff.targets.len());
    for target in &handoff.targets {
        target.validate()?;
        states.push(state_from_target(target));
    }
    let targets = bson::serialize_to_bson(&states)
        .map_err(|_| WriterError::Invalid("late mint watch targets"))?;
    Ok(doc! {
        "status": "active",
        "targets": targets,
        "created_at_ms": settled_at_ms,
        "next_patrol_at_ms": times.next_patrol_at_ms,
        "expires_at_ms": times.expires_at_ms,
        "attempts": 0_i64,
    })
}

// formal: core — Decode the targets, require one and check each in its order. | outbox_late_mint_watch_rules::watch_has_targets
pub fn decode_watch_targets(
    watch: &Document,
) -> Result<Vec<LateMintWatchTargetState>, WriterError> {
    let targets: Vec<LateMintWatchTargetState> = bson::deserialize_from_bson(
        watch
            .get("targets")
            .cloned()
            .ok_or(WriterError::Invalid("late mint watch targets"))?,
    )
    .map_err(|_| WriterError::Invalid("late mint watch targets"))?;
    if !watch_has_targets(targets.len()) {
        return Err(WriterError::Invalid("late mint watch targets"));
    }
    for target in &targets {
        validate_target_state(target)?;
    }
    Ok(targets)
}

/// Fail-closed closure validator for physical account erasure: requires valid
/// terminal status, absence of an active claim, closed targets, valid watch
/// lifecycle timestamps (`expires_at_ms > created_at_ms`), and valid terminal
/// evidence (`exhausted_at_ms >= expires_at_ms` for exhaustion; `revoked_at_ms`
/// and matching non-empty `revoked_keys` for revocation, plus
/// `revoked_at_ms >= expires_at_ms` if any sibling target closed exhausted).
// formal: core — Read the watch and its targets. An unreadable field leaves the watch open. | outbox_late_mint_watch_rules::closed_watch
pub fn validate_closed_watch(watch: &Document) -> bool {
    read_ended_watch(watch).is_ok_and(|(times, targets, end)| {
        closed_watch(EndedWatch {
            claimed: watch.contains_key("claim"),
            created_at_ms: times.0,
            expires_at_ms: times.1,
            targets: &targets,
            end,
        })
    })
}

type EndedRecord = ((i64, i64), Vec<EndedTarget>, WatchEnd);

// formal: core — Read times and targets first, then select evidence by stored_watch_end. Revocation uses revoked_keys_agree. | outbox_late_mint_watch_rules::stored_watch_end
fn read_ended_watch(watch: &Document) -> Result<EndedRecord, WriterError> {
    let status = string(watch, "status")?;
    let times = (
        integer(watch, "created_at_ms")?,
        integer(watch, "expires_at_ms")?,
    );
    let targets = decode_watch_targets(watch)?;
    let ended: Vec<EndedTarget> = targets.iter().map(ended_target).collect();
    let end = match stored_watch_end(status) {
        StoredWatchEnd::Exhausted => WatchEnd::Exhausted {
            at_ms: integer(watch, "exhausted_at_ms")?,
        },
        StoredWatchEnd::Revoked => {
            let at_ms = integer(watch, "revoked_at_ms")?;
            let stored = watch
                .get_array("revoked_keys")
                .ok()
                .and_then(|keys| keys.iter().map(Bson::as_str).collect::<Option<Vec<_>>>())
                .ok_or(WriterError::Invalid("late mint watch revoked keys"))?;
            let expected: Vec<&str> = targets
                .iter()
                .flat_map(|target| target.revoked_key_ids.iter().map(String::as_str))
                .collect();
            WatchEnd::Revoked {
                in_time: revoked_watch_time(times.0, times.1, at_ms, any_target_exhausted(&ended)),
                same_keys: revoked_keys_agree(&stored, &expected),
            }
        }
        StoredWatchEnd::Unknown => return Err(WriterError::Invalid("late mint watch status")),
    };
    Ok((times, ended, end))
}

// formal: core — Require a target, check each in its order and store them. | outbox_late_mint_watch_rules::watch_has_targets
pub fn encode_targets(targets: &[LateMintWatchTargetState]) -> Result<Bson, WriterError> {
    if !watch_has_targets(targets.len()) {
        return Err(WriterError::Invalid("late mint watch targets"));
    }
    for target in targets {
        validate_target_state(target)?;
    }
    bson::serialize_to_bson(targets).map_err(|_| WriterError::Invalid("late mint watch targets"))
}

// formal: core — Keep is_closed and the exhaustion decision for the same stored target. | outbox_late_mint_watch_rules::target_was_exhausted
pub(super) fn ended_target(target: &LateMintWatchTargetState) -> EndedTarget {
    EndedTarget {
        closed: target.is_closed(),
        exhausted: target_was_exhausted(target.status),
    }
}

// formal: core — Read the active watch, its targets, its attempts, its revision and then its claim. | outbox_late_mint_watch_rules::watch_revision
pub fn decode_watch_candidate(row: &Document) -> Result<LateMintWatchCandidate, WriterError> {
    let watch = row
        .get_document(LATE_MINT_WATCH_FIELD)
        .map_err(|_| WriterError::Invalid("late mint watch document"))?;
    if !watch_is_active(string(watch, "status")?) {
        return Err(WriterError::Invalid("late mint watch status"));
    }
    let targets = decode_watch_targets(watch)?;
    let attempts = u64::try_from(integer(watch, "attempts")?)
        .map_err(|_| WriterError::Invalid("late mint watch attempts"))?;
    let revision = optional_integer(watch, "claim_revision")?;
    let claim_revision = claim_number(attempts, revision, false)?;
    let stored_claim = watch.get("claim");
    if let Some(claim) = stored_claim {
        let claim = claim
            .as_document()
            .ok_or(WriterError::Invalid("watch claim document"))?;
        claim_number(attempts, revision, true)?;
        string(claim, "member")?;
        if !watch_claim_lease(integer(claim, "lease_until_ms")?) {
            return Err(WriterError::Invalid("watch claim lease expiry"));
        }
    }
    Ok(LateMintWatchCandidate {
        debt_key: string(row, "_id")?.to_owned(),
        sandbox_id: string(row, "sandbox_id")?.to_owned(),
        owner_id: SubjectId::new(string(row, "owner_id")?),
        shard_id: u16::try_from(integer(row, "shard_id")?)
            .map_err(|_| WriterError::Invalid("stored shard"))?,
        targets,
        next_patrol_at_ms: integer(watch, "next_patrol_at_ms")?,
        expires_at_ms: integer(watch, "expires_at_ms")?,
        attempts,
        claim_revision,
        stored_claim: stored_claim.cloned(),
        stored_claim_revision: watch.get("claim_revision").cloned(),
    })
}

// formal: core — Give the revision of the last claim, or the error of a damaged or missing one. | outbox_late_mint_watch_rules::watch_revision
fn claim_number(
    attempts: u64,
    revision: Option<i64>,
    claimed: bool,
) -> Result<Option<u64>, WriterError> {
    match watch_revision(attempts, revision, claimed) {
        WatchRevision::Unclaimed => Ok(None),
        WatchRevision::Claimed(revision) => Ok(Some(revision)),
        WatchRevision::Malformed => Err(WriterError::Invalid("watch claim revision")),
        WatchRevision::Missing => Err(WriterError::Invalid("watch claim revision missing")),
    }
}
