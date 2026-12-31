//! Typed codecs, validation, and closure predicates for `late_mint_watch`.

use super::*;
use cma_sandbox_ops::outbox_finality_rules::{
    revoked_watch_time, watch_target_evidence, WatchTarget, WatchTargetEvidence,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LateMintWatchTarget {
    pub mint_op_id: String,
    pub provider_identity: String,
    pub request_digest: String,
}

impl LateMintWatchTarget {
    pub(super) fn validate(&self) -> Result<(), WriterError> {
        nonempty(&self.mint_op_id)?;
        PreparedMintIdentity {
            provider_identity: self.provider_identity.clone(),
            request_digest: self.request_digest.clone(),
        }
        .validate()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LateMintTargetStatus {
    Active,
    Revoked,
    Exhausted,
}

fn default_target_status() -> LateMintTargetStatus {
    LateMintTargetStatus::Active
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LateMintWatchTargetState {
    pub mint_op_id: String,
    pub provider_identity: String,
    pub request_digest: String,
    #[serde(default = "default_target_status")]
    pub status: LateMintTargetStatus,
    #[serde(default)]
    pub observed_key_ids: Vec<String>,
    #[serde(default)]
    pub revoked_key_ids: Vec<String>,
}

impl LateMintWatchTargetState {
    pub(super) fn from_target(target: &LateMintWatchTarget) -> Self {
        Self {
            mint_op_id: target.mint_op_id.clone(),
            provider_identity: target.provider_identity.clone(),
            request_digest: target.request_digest.clone(),
            status: LateMintTargetStatus::Active,
            observed_key_ids: Vec::new(),
            revoked_key_ids: Vec::new(),
        }
    }

    pub(super) fn validate(&self) -> Result<(), WriterError> {
        nonempty(&self.mint_op_id)?;
        PreparedMintIdentity {
            provider_identity: self.provider_identity.clone(),
            request_digest: self.request_digest.clone(),
        }
        .validate()?;
        for key in self
            .observed_key_ids
            .iter()
            .chain(self.revoked_key_ids.iter())
        {
            nonempty(key)?;
        }
        match self.evidence() {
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

    pub(crate) fn is_closed(&self) -> bool {
        matches!(self.evidence(), WatchTargetEvidence::Closed)
    }

    fn evidence(&self) -> WatchTargetEvidence {
        let status = match self.status {
            LateMintTargetStatus::Active => WatchTarget::Active,
            LateMintTargetStatus::Revoked => WatchTarget::Revoked,
            LateMintTargetStatus::Exhausted => WatchTarget::Exhausted,
        };
        watch_target_evidence(
            status,
            self.observed_key_ids.len(),
            self.revoked_key_ids.len(),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LateMintWatchHandoff {
    pub targets: Vec<LateMintWatchTarget>,
    pub initial_delay_ms: i64,
    pub horizon_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LateMintWatchCandidate {
    pub debt_key: String,
    pub sandbox_id: String,
    pub owner_id: SubjectId,
    pub shard_id: u16,
    pub targets: Vec<LateMintWatchTargetState>,
    pub next_patrol_at_ms: i64,
    pub expires_at_ms: i64,
    pub attempts: u64,
    pub claim_revision: Option<u64>,
    pub(super) stored_claim: Option<Bson>,
    pub(super) stored_claim_revision: Option<Bson>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LateMintWatchClaim {
    pub debt_key: String,
    pub member: String,
    pub revision: u64,
    pub lease_until_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LateMintWatchOutcome {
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

pub(in crate::store::outbox_debts) fn settled_with_watch_fields(
    evidence_id: &str,
    watch: Option<&LateMintWatchHandoff>,
    now_ms: i64,
) -> Result<Document, WriterError> {
    nonempty(evidence_id)?;
    if evidence_id.len() > 256 {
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

pub(super) fn encode_initial_watch(
    handoff: &LateMintWatchHandoff,
    settled_at_ms: i64,
) -> Result<Document, WriterError> {
    if handoff.targets.is_empty()
        || handoff.initial_delay_ms <= 0
        || handoff.horizon_ms < handoff.initial_delay_ms
    {
        return Err(WriterError::Invalid("late mint watch handoff"));
    }
    let mut states = Vec::with_capacity(handoff.targets.len());
    for target in &handoff.targets {
        target.validate()?;
        states.push(LateMintWatchTargetState::from_target(target));
    }
    let targets = mongodb::bson::serialize_to_bson(&states)
        .map_err(|_| WriterError::Invalid("late mint watch targets"))?;
    Ok(doc! {
        "status": "active",
        "targets": targets,
        "created_at_ms": settled_at_ms,
        "next_patrol_at_ms": settled_at_ms.saturating_add(handoff.initial_delay_ms),
        "expires_at_ms": settled_at_ms.saturating_add(handoff.horizon_ms),
        "attempts": 0_i64,
    })
}

pub(super) fn decode_watch_targets(
    watch: &Document,
) -> Result<Vec<LateMintWatchTargetState>, WriterError> {
    let targets: Vec<LateMintWatchTargetState> = mongodb::bson::deserialize_from_bson(
        watch
            .get("targets")
            .cloned()
            .ok_or(WriterError::Invalid("late mint watch targets"))?,
    )
    .map_err(|_| WriterError::Invalid("late mint watch targets"))?;
    if targets.is_empty() {
        return Err(WriterError::Invalid("late mint watch targets"));
    }
    for target in &targets {
        target.validate()?;
    }
    Ok(targets)
}

/// Fail-closed closure validator for physical account erasure: requires valid
/// terminal status, absence of an active claim, closed targets, valid watch
/// lifecycle timestamps (`expires_at_ms > created_at_ms`), and valid terminal
/// evidence (`exhausted_at_ms >= expires_at_ms` for exhaustion; `revoked_at_ms`
/// and matching non-empty `revoked_keys` for revocation, plus
/// `revoked_at_ms >= expires_at_ms` if any sibling target closed exhausted).
pub(super) fn validate_closed_watch(watch: &Document) -> bool {
    if watch.contains_key("claim") {
        return false;
    }
    let Ok(status) = string(watch, "status") else {
        return false;
    };
    let (Ok(created_at_ms), Ok(expires_at_ms)) = (
        integer(watch, "created_at_ms"),
        integer(watch, "expires_at_ms"),
    ) else {
        return false;
    };
    if expires_at_ms <= created_at_ms {
        return false;
    }
    let Ok(targets) = decode_watch_targets(watch) else {
        return false;
    };
    if !targets.iter().all(LateMintWatchTargetState::is_closed) {
        return false;
    }
    match status {
        "exhausted" => {
            if !targets
                .iter()
                .all(|t| t.status == LateMintTargetStatus::Exhausted)
            {
                return false;
            }
            integer(watch, "exhausted_at_ms")
                .is_ok_and(|exhausted_at_ms| exhausted_at_ms >= expires_at_ms)
        }
        "revoked" => {
            let Ok(revoked_at_ms) = integer(watch, "revoked_at_ms") else {
                return false;
            };
            if !revoked_watch_time(
                created_at_ms,
                expires_at_ms,
                revoked_at_ms,
                targets
                    .iter()
                    .any(|t| t.status == LateMintTargetStatus::Exhausted),
            ) {
                return false;
            }
            let Ok(raw_keys) = watch.get_array("revoked_keys") else {
                return false;
            };
            let mut stored_keys = Vec::with_capacity(raw_keys.len());
            for item in raw_keys {
                let Some(key) = item.as_str() else {
                    return false;
                };
                if key.trim().is_empty() {
                    return false;
                }
                stored_keys.push(key.to_owned());
            }
            stored_keys.sort();
            stored_keys.dedup();
            let mut expected_keys: Vec<String> = targets
                .iter()
                .flat_map(|t| t.revoked_key_ids.iter().cloned())
                .collect();
            expected_keys.sort();
            expected_keys.dedup();
            !expected_keys.is_empty() && stored_keys == expected_keys
        }
        _ => false,
    }
}

pub(super) fn encode_targets(targets: &[LateMintWatchTargetState]) -> Result<Bson, WriterError> {
    if targets.is_empty() {
        return Err(WriterError::Invalid("late mint watch targets"));
    }
    for target in targets {
        target.validate()?;
    }
    mongodb::bson::serialize_to_bson(targets)
        .map_err(|_| WriterError::Invalid("late mint watch targets"))
}

pub(super) fn decode_watch_candidate(
    row: &Document,
) -> Result<LateMintWatchCandidate, WriterError> {
    let watch = row
        .get_document(LATE_MINT_WATCH_FIELD)
        .map_err(|_| WriterError::Invalid("late mint watch document"))?;
    if string(watch, "status")? != "active" {
        return Err(WriterError::Invalid("late mint watch status"));
    }
    let targets = decode_watch_targets(watch)?;
    let attempts = u64::try_from(integer(watch, "attempts")?)
        .map_err(|_| WriterError::Invalid("late mint watch attempts"))?;
    let claim_revision = optional_integer(watch, "claim_revision")?
        .map(|revision| {
            u64::try_from(revision)
                .ok()
                .filter(|revision| *revision > 0)
                .ok_or(WriterError::Invalid("watch claim revision"))
        })
        .transpose()?;
    if attempts != 0 && claim_revision.is_none() {
        return Err(WriterError::Invalid("watch claim revision missing"));
    }
    let stored_claim = watch.get("claim");
    if let Some(claim) = stored_claim {
        let claim = claim
            .as_document()
            .ok_or(WriterError::Invalid("watch claim document"))?;
        claim_revision.ok_or(WriterError::Invalid("watch claim revision missing"))?;
        string(claim, "member")?;
        if integer(claim, "lease_until_ms")? <= 0 {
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

#[cfg(test)]
#[path = "codec_tests.rs"]
mod tests;
