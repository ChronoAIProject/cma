//! The claim on a cleanup debt: the row that was found, the claim that was taken and the end of its attempt.

use bson::{doc, Bson, Document};
use cma_core_store::outbox_claim_storage::{ClaimRows, ClaimTime, DebtClaim, ReadDebt};
use cma_core_store::outbox_debt_state::counters_exhausted;
use cma_core_store::outbox_debt_storage::{self, WriterError};
use cma_types::{CompensationDebtKind, DerivedOpKey, OutboxStatus, SubjectId, SHARD_BUCKET_COUNT};
use layer2_core::sandbox::RetirementAuthorityVersion;

use crate::outbox_attempt_rules::{
    attempt_admission, attempt_end, attempt_step, claim_refusal, discovered_invalid_metadata,
    holder_to_ask, next_debt_revision, AttemptAdmission, AttemptEnd, AttemptReport,
};
use crate::outbox_candidate::CANDIDATE_EFFECT_FIELDS;
use crate::outbox_claim_rules::{claim_admitted, outbox_page, OutboxPage};
use crate::outbox_custody_rules::custody_write_matched;
use crate::outbox_debt_evidence_rules::debt_effect;
use crate::outbox_metrics::OutboxInventory;
use crate::outbox_records::admission::{encode_admission, ADMISSION};
use crate::outbox_records::fields::{encode, integer, status};
use crate::outbox_records::home_state::{
    valid_home_group_finality, validate_reservation_finality, HomeReleaseFinality,
    HomeReleaseTarget, HomeReservationFinality,
};
use crate::outbox_records::identity::{nonempty, DebtOriginExt as _};
use crate::outbox_records::late_mint_watch::{settled_with_watch_fields, LateMintWatchHandoff};
use crate::outbox_records::{kind, signed, DebtPayload};
use crate::outbox_rules::{outbox_claim_live, AttemptError};
use crate::outbox_shared_values::Origin;
use crate::outbox_stored_fields_rules::{stored_due_floor, StoredDue};

/// The sealed authority with the version of the owner's grant.
pub type SealedCredentialAuthority =
    outbox_debt_storage::SealedCredentialAuthority<RetirementAuthorityVersion>;

/// A debt as a worker found it. The `stored_` fields are the values of the row, unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebtCandidate {
    pub debt_key: String,
    pub sandbox_id: String,
    pub kind: CompensationDebtKind,
    pub mint_quiescence_anchor_ms: Option<i64>,
    pub credential_issuance_authority: Option<SealedCredentialAuthority>,
    pub next_attempt_at_ms: i64,
    pub origin_fence: Option<u64>,
    pub shard_id: u16,
    pub attempts: u64,
    pub claim_revision: Option<u64>,
    pub owner_id: SubjectId,
    pub origin: Option<Origin>,
    pub payload: DebtPayload,
    pub reauthorization_parked: bool,
    pub reauthorization_admission: Option<RetirementAuthorityVersion>,
    pub sealed_grant: Option<RetirementAuthorityVersion>,
    pub stored_origin_fence: Option<Bson>,
    pub stored_claim: Option<Bson>,
    pub stored_claim_revision: Option<Bson>,
    pub stored_effect: Document,
}

impl DebtCandidate {
    /// Historical rows lack an admitted operation. Dispatch those through
    /// their preserved provider evidence.
    // formal: blocked — Derive the effect key from exactly the values that outbox_debt_evidence_rules::debt_effect names. | cma_types::DeterministicKeyTree | The key builder is outside that proof. | outbox_debt_claim::only_a_recorded_origin_with_a_readable_payload_names_an_effect
    pub fn effect_key(&self, action: &str, target: &str) -> Option<DerivedOpKey> {
        let effect = debt_effect(
            self.origin.as_ref(),
            self.payload.is_readable(),
            self.kind,
            action,
            target,
        )?;
        Some(effect.origin.key_tree().compensation_effect_key(
            effect.kind,
            effect.action,
            effect.target,
        ))
    }

    /// A debt whose counters cannot rise is found as a refused one.
    // formal: blocked — Apply the Core Store counter ceiling to the payload found by the worker. | cma_core_store::outbox_debt_state::counters_exhausted | The foreign contract decides both counters. Only exhaustion replaces the payload. | outbox_debt_claim::only_an_exhausted_counter_replaces_the_payload
    pub fn with_counters_checked(mut self) -> Self {
        if counters_exhausted(self.attempts, self.claim_revision) {
            self.payload = DebtPayload::Invalid(AttemptError::CounterExhausted);
        }
        self
    }

    // formal: no decision — Name the refusal of a payload that cannot be read.
    fn refusal(&self) -> Option<AttemptError> {
        match &self.payload {
            DebtPayload::Invalid(error) => Some(*error),
            _ => None,
        }
    }

    // formal: no decision — Borrow every stored value that the claim compares.
    fn as_read(&self) -> Result<ReadDebt<'_>, WriterError> {
        Ok(ReadDebt {
            debt_key: &self.debt_key,
            sandbox_id: &self.sandbox_id,
            owner_id: self.owner_id.as_str(),
            shard_id: self.shard_id,
            kind: self.kind.as_str(),
            attempts: signed(self.attempts)?,
            next_attempt_at_ms: self.next_attempt_at_ms,
            stored_fence: self.stored_origin_fence.as_ref(),
            stored_claim: self.stored_claim.as_ref(),
            stored_claim_revision: self.stored_claim_revision.as_ref(),
            stored_effect: &self.stored_effect,
            effect_fields: CANDIDATE_EFFECT_FIELDS,
        })
    }
}

/// The Home evidence that the settlement of a claimed debt must match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaimedHome {
    Reservation(Box<layer3_adapter::agent_sandbox::NativePoolCleanup>),
    Group(Vec<HomeReleaseTarget>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimToken {
    pub debt_key: String,
    pub member: String,
    pub revision: u64,
    pub expires_at_ms: i64,
    /// The refusal of the exact claimed row or its discovery candidate. It
    /// decides before any effect, since discovery may predate the claim.
    pub invalid: Option<AttemptError>,
    pub settlement_blocked: bool,
    pub home: Option<Box<ClaimedHome>>,
    pub stored_effect: Document,
}

impl ClaimToken {
    // formal: no decision — Return the recorded refusal of the claimed row.
    pub fn invalid(&self) -> Option<AttemptError> {
        self.invalid
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaimOutcome {
    Claimed(ClaimToken),
    Isolated(AttemptError),
    Superseded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttemptResult {
    /// Record a qualified owner authority and release the claim unsent.
    Readmit {
        admission: RetirementAuthorityVersion,
    },
    Settled {
        evidence_id: String,
    },
    SettledWithLateMintWatch {
        evidence_id: String,
        watch: LateMintWatchHandoff,
    },
    ReservationSettled {
        finality: Box<HomeReservationFinality>,
    },
    HomeGroupSettled {
        finality: Vec<HomeReleaseFinality>,
    },
    Retry {
        next_attempt_at_ms: i64,
        error: AttemptError,
    },
    DeferMintQuiescence {
        next_attempt_at_ms: i64,
        anchor_ms: Option<i64>,
    },
    DeadLetter {
        error: AttemptError,
    },
    Hold {
        error: AttemptError,
    },
}

impl AttemptResult {
    // formal: core — Raise only the due time of a repeat and keep every other result. | outbox_stored_fields_rules::stored_due_floor
    pub fn clamp_retry_due(self, min_due_ms: i64) -> Self {
        let attempt = match self {
            Self::Retry {
                next_attempt_at_ms,
                error,
            } => StoredDue::Retry(next_attempt_at_ms, error),
            Self::DeferMintQuiescence {
                next_attempt_at_ms,
                anchor_ms,
            } => StoredDue::Defer(next_attempt_at_ms, anchor_ms),
            other => StoredDue::Unchanged(other),
        };
        match stored_due_floor(attempt, min_due_ms) {
            StoredDue::Retry(next_attempt_at_ms, error) => Self::Retry {
                next_attempt_at_ms,
                error,
            },
            StoredDue::Defer(next_attempt_at_ms, anchor_ms) => Self::DeferMintQuiescence {
                next_attempt_at_ms,
                anchor_ms,
            },
            StoredDue::Unchanged(other) => other,
        }
    }

    // formal: no decision — Name the kind of the result with the value that its rule reads.
    fn report(&self) -> AttemptReport {
        match self {
            Self::Settled { .. } | Self::SettledWithLateMintWatch { .. } => AttemptReport::Settled,
            Self::ReservationSettled { .. } | Self::HomeGroupSettled { .. } => {
                AttemptReport::HomeSettled
            }
            Self::Readmit { .. } => AttemptReport::Readmitted,
            Self::Hold { error } => AttemptReport::Held { error: *error },
            Self::Retry {
                next_attempt_at_ms, ..
            }
            | Self::DeferMintQuiescence {
                next_attempt_at_ms, ..
            } => AttemptReport::Repeated {
                next_at_ms: *next_attempt_at_ms,
            },
            Self::DeadLetter { .. } => AttemptReport::DeadLetter,
        }
    }
}

/// Refuse a shard that does not exist.
// formal: core — Ask only for the known shards. | outbox_claim_rules::outbox_page
pub fn known_shards(shards: &[u16]) -> Result<(), WriterError> {
    match outbox_page(shards, SHARD_BUCKET_COUNT, 0) {
        OutboxPage::UnknownShard => Err(WriterError::Invalid("outbox shard")),
        _ => Ok(()),
    }
}

/// Whether the store is asked for a page of these shards.
// formal: core — Refuse an unknown shard first, then a page that is too large. | outbox_claim_rules::outbox_page
pub fn page_is_read(shards: &[u16], limit: u16) -> Result<bool, WriterError> {
    match outbox_page(shards, SHARD_BUCKET_COUNT, limit) {
        OutboxPage::UnknownShard => Err(WriterError::Invalid("outbox shard")),
        OutboxPage::TooLarge => Err(WriterError::Invalid("outbox page size")),
        OutboxPage::Empty => Ok(false),
        OutboxPage::Read => Ok(true),
    }
}

/// What the store answered to a claim.
#[derive(Debug, Clone, PartialEq)]
pub enum DebtClaimWrite {
    Taken { row: Document, revision: u64 },
    Isolated,
    Superseded,
}

/// Claim a debt that was found, or close it when its counters cannot rise.
// formal: core — Check the member and time, ask whether a former holder has ended, then close or claim. Only the original discovery error supplies the metadata bit through discovered_invalid_metadata. | outbox_claim_rules::claim_admitted
pub async fn claim_debt(
    rows: ClaimRows<'_>,
    found: &DebtCandidate,
    member: &str,
    now_ms: i64,
    expires_at_ms: i64,
) -> Result<DebtClaimWrite, WriterError> {
    nonempty(member)?;
    if !claim_admitted(now_ms, expires_at_ms, found.next_attempt_at_ms) {
        return Err(WriterError::Invalid("claim lease"));
    }
    let claim = found.stored_claim.as_ref().and_then(Bson::as_document);
    let holder = claim.and_then(|claim| claim.get_str("member").ok());
    let ended_holder = match holder_to_ask(holder, member) {
        Some(holder) if rows.ended_holder(holder).await? => Some(holder),
        _ => None,
    };
    let time = ClaimTime {
        expires_at_ms,
        ended_holder,
    };
    let read = found.as_read()?;
    if counters_exhausted(found.attempts, found.claim_revision) {
        let error = AttemptError::CounterExhausted.as_str();
        let matched = rows.isolate(read, time, error).await?;
        return Ok(if custody_write_matched(matched) {
            DebtClaimWrite::Isolated
        } else {
            DebtClaimWrite::Superseded
        });
    }
    let last = found.claim_revision.map(signed).transpose()?;
    let revision =
        next_debt_revision(last).ok_or(WriterError::Invalid("claim revision exhausted"))?;
    let claim = DebtClaim {
        member,
        revision,
        invalid_metadata: discovered_invalid_metadata(found.refusal()),
    };
    let row = rows.claim(read, time, claim).await?;
    Ok(
        row.map_or(DebtClaimWrite::Superseded, |row| DebtClaimWrite::Taken {
            row,
            revision: revision as u64,
        }),
    )
}

/// The token of a taken claim. `claimed` is the debt as it was read back with the claim.
// formal: core — Keep the refusal of the discovery before that of the claimed row. | outbox_attempt_rules::claim_refusal
pub fn claim_token(
    found: &DebtCandidate,
    claimed: DebtCandidate,
    member: &str,
    revision: u64,
    expires_at_ms: i64,
) -> Result<ClaimToken, WriterError> {
    let invalid = claim_refusal(found.refusal(), claimed.refusal());
    let acquired = claimed
        .stored_claim
        .ok_or(WriterError::Invalid("missing acquired claim"))?;
    let mut stored_effect = claimed.stored_effect;
    stored_effect.insert("claim", acquired);
    let settlement_blocked = matches!(
        claimed.payload,
        DebtPayload::MigratedCredential {
            unobserved: true,
            ..
        }
    );
    let home = match claimed.payload {
        DebtPayload::HomeReservation(reservation) => Some(ClaimedHome::Reservation(reservation)),
        DebtPayload::HomeGroup(homes) => Some(ClaimedHome::Group(homes)),
        _ => None,
    };
    Ok(ClaimToken {
        debt_key: claimed.debt_key,
        member: member.to_owned(),
        revision,
        expires_at_ms,
        invalid,
        settlement_blocked,
        home: home.map(Box::new),
        stored_effect,
    })
}

/// The counters of a claim whose result may be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttemptCounters {
    pub revision: i64,
    pub attempts: i64,
}

/// Check the claim before the row is read again. Without counters the claim has ended.
// formal: core — Ask for the time of the claim, then for a refused debt, then for the count, also through attempt_admission. | outbox_rules::outbox_claim_live
pub fn attempt_counters(
    claim: &ClaimToken,
    outcome: &AttemptResult,
    now_ms: i64,
) -> Result<Option<AttemptCounters>, WriterError> {
    if !outbox_claim_live(now_ms, claim.expires_at_ms) {
        return Ok(None);
    }
    let dead_letter = match outcome {
        AttemptResult::DeadLetter { error } => Some(*error),
        _ => None,
    };
    // The claim's refusal must be answered before reading a revision or the attempt counter.
    if matches!(
        attempt_admission(claim.invalid, dead_letter, None),
        AttemptAdmission::RefusedDebt
    ) {
        return Err(WriterError::Invalid("invalid debt requires dead letter"));
    }
    // The claim wrote the revision and compared the count, so both are stored integers.
    let revision = signed(claim.revision)?;
    let attempts = integer(&claim.stored_effect, "attempts")?;
    match attempt_admission(claim.invalid, dead_letter, Some(attempts)) {
        AttemptAdmission::Admitted => Ok(Some(AttemptCounters { revision, attempts })),
        AttemptAdmission::RefusedDebt => {
            Err(WriterError::Invalid("invalid debt requires dead letter"))
        }
        AttemptAdmission::Exhausted => {
            Err(WriterError::Invalid("debt attempt counter is exhausted"))
        }
    }
}

/// The status and the fields that the end of an attempt writes.
// formal: core — Ask how the debt goes on, then encode the evidence of that end, also through home_reservation_finality, home_group_finality. | outbox_attempt_rules::attempt_end
pub fn attempt_fields(
    claim: &ClaimToken,
    counters: AttemptCounters,
    outcome: AttemptResult,
    now_ms: i64,
) -> Result<(OutboxStatus, Document), WriterError> {
    let end = attempt_end(
        outcome.report(),
        claim.settlement_blocked,
        claim.home.is_some(),
        counters.revision,
        counters.attempts,
        now_ms,
    );
    let status = match end {
        AttemptEnd::NeedsEvidence => {
            return Err(WriterError::Invalid(
                "debt requires qualified settlement evidence",
            ))
        }
        AttemptEnd::HoldReason => return Err(WriterError::Invalid("hold reason")),
        AttemptEnd::RetryTime => return Err(WriterError::Invalid("retry due time")),
        AttemptEnd::Exhausted => {
            let error = AttemptError::CounterExhausted.as_str();
            return Ok((OutboxStatus::DeadLetter, doc! {"last_error": error}));
        }
        AttemptEnd::Settled => OutboxStatus::Settled,
        AttemptEnd::Pending => OutboxStatus::Pending,
        AttemptEnd::DeadLetter => OutboxStatus::DeadLetter,
    };
    let fields = match outcome {
        AttemptResult::ReservationSettled { finality } => {
            let Some(ClaimedHome::Reservation(original)) = claim.home.as_deref() else {
                return Err(WriterError::Invalid("missing home reservation"));
            };
            validate_reservation_finality(original, &finality)?;
            doc! {"settlement": {
                "at_ms": now_ms,
                "evidence_id": &finality.evidence_id,
                "reservation_finality": encode(finality.as_ref())?,
            }}
        }
        AttemptResult::HomeGroupSettled { finality } => {
            let valid = matches!(
                claim.home.as_deref(),
                Some(ClaimedHome::Group(targets))
                    if valid_home_group_finality(&claim.debt_key, targets, &finality)
            );
            if !valid {
                return Err(WriterError::Invalid("home group finality evidence"));
            }
            let evidence = bson::serialize_to_bson(&finality)
                .map_err(|_| WriterError::Invalid("home group finality BSON"))?;
            doc! {"settlement": {
                "at_ms": now_ms,
                "evidence_id": &finality[0].evidence_id,
                "home_group_finality": evidence,
            }}
        }
        AttemptResult::Settled { evidence_id } => {
            settled_with_watch_fields(&evidence_id, None, now_ms)?
        }
        AttemptResult::SettledWithLateMintWatch { evidence_id, watch } => {
            settled_with_watch_fields(&evidence_id, Some(&watch), now_ms)?
        }
        // The eligible due time stays; a successor re-reads and qualifies.
        AttemptResult::Readmit { admission } => {
            let admission = encode_admission(&admission)?;
            let error = AttemptError::ReauthorizationRequired.as_str();
            doc! {"last_error": error, ADMISSION: admission}
        }
        // A held debt keeps its target, fence and due time outside
        // automatic discovery until an operator resumes it.
        AttemptResult::Hold { error } => doc! {
            "last_error": error.as_str(),
            "hold": {"reason": error.as_str(), "at_ms": now_ms},
        },
        AttemptResult::Retry {
            next_attempt_at_ms,
            error,
        } => doc! {"next_attempt_at_ms": next_attempt_at_ms, "last_error": error.as_str()},
        AttemptResult::DeferMintQuiescence {
            next_attempt_at_ms,
            anchor_ms,
        } => {
            let error = AttemptError::Unavailable.as_str();
            let mut fields = doc! {"next_attempt_at_ms": next_attempt_at_ms, "last_error": error};
            if let Some(anchor_ms) = anchor_ms {
                fields.insert("pending_activated_at_ms", anchor_ms);
            }
            fields
        }
        AttemptResult::DeadLetter { error } => doc! {"last_error": error.as_str()},
    };
    Ok((status, fields))
}

/// The update that writes the end of an attempt and releases its claim.
// formal: core — Count the attempt as long as the count can rise. Only a settlement removes the last error. | outbox_attempt_rules::attempt_step
pub fn attempt_update(status: OutboxStatus, mut fields: Document, attempts: i64) -> Document {
    fields.insert("status", status.as_str());
    let mut unset = doc! {"claim": ""};
    if status == OutboxStatus::Settled {
        unset.insert("last_error", "");
    }
    doc! {"$set": fields, "$unset": unset, "$inc": {"attempts": attempt_step(attempts)}}
}

/// Read one group of the inventory.
// formal: blocked — Read the labels, the number and the age of one group. | BSON boundary | The stored document is outside the proof. | outbox_debt_claim::an_inventory_group_keeps_its_labels_and_numbers
pub fn read_inventory(group: &Document) -> Result<OutboxInventory, WriterError> {
    let labels = group
        .get_document("_id")
        .map_err(|_| WriterError::Invalid("inventory labels"))?;
    Ok(OutboxInventory {
        kind: kind(labels)?,
        status: status(labels)?,
        count: u64::try_from(integer(group, "count")?)
            .map_err(|_| WriterError::Invalid("inventory count"))?,
        oldest_created_at_ms: integer(group, "oldest_created_at_ms")?,
    })
}
