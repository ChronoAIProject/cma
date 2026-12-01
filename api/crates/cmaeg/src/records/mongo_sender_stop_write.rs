use super::{SenderStopRecords, SenderStopStage, VERSION};
use cma_resource_execution_protocol::{
    sender::{SenderIdentityV1, SenderStopReceiptV1, SenderStopRequestV1},
    Digest, EffectJournalV1, Generation, ProtocolError,
};
use cmaeg_core::seal::{sender_stop as seal, MasterKeyRing, SealError};
use mongodb::{
    bson::{doc, spec::BinarySubtype, Binary},
    options::WriteConcern,
};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// The expected request comes from the admitted operation, and the audience
/// comes from the authenticated control session.
pub struct AdmittedSenderStop<'a>(OriginalSenderStop<'a>);

struct OriginalSenderStop<'a> {
    request: &'a SenderStopRequestV1,
    key: Digest,
}

impl<'a> OriginalSenderStop<'a> {
    fn new(request: &'a SenderStopRequestV1) -> Result<Self, ProtocolError> {
        Ok(Self {
            request,
            key: request.original_key()?,
        })
    }
}

impl<'a> AdmittedSenderStop<'a> {
    pub fn verify(
        request: &SenderStopRequestV1,
        expected: &'a SenderStopRequestV1,
        authenticated: &SenderIdentityV1,
    ) -> Result<Self, SenderStopWriteError> {
        request.validate_for(expected, authenticated)?;
        Ok(Self(OriginalSenderStop::new(expected)?))
    }
}

/// A grant supplied by the trusted recovery authorization source. The grant
/// covers the complete original request because the storage key omits the operation and boot.
pub struct SenderStopReadGrant<'a> {
    pub original_request: &'a SenderStopRequestV1,
    pub reader: &'a SenderIdentityV1,
}

/// Permission to recover one original operation under the current identity.
///
/// ```compile_fail
/// use cmaeg::records::mongo::sender_stop::{
///     SenderStopRecords, SenderStopRecovery, SenderStopWrite,
/// };
/// use cmaeg_core::seal::MasterKeyRing;
///
/// async fn write_with_read_grant(
///     records: &SenderStopRecords,
///     keys: &MasterKeyRing,
///     recovery: &SenderStopRecovery<'_>,
/// ) {
///     records.write(keys, recovery, SenderStopWrite::Request).await.unwrap();
/// }
/// ```
pub struct SenderStopRecovery<'a>(OriginalSenderStop<'a>);

impl<'a> SenderStopRecovery<'a> {
    pub fn verify(
        original_request: &SenderStopRequestV1,
        authenticated: &SenderIdentityV1,
        grant: Option<SenderStopReadGrant<'a>>,
    ) -> Result<Self, SenderStopWriteError> {
        let grant = grant
            .filter(|grant| grant.reader == authenticated)
            .ok_or(ProtocolError::AudienceMismatch)?;
        if original_request != grant.original_request {
            return Err(ProtocolError::EvidenceMismatch.into());
        }
        Ok(Self(OriginalSenderStop::new(grant.original_request)?))
    }
}

/// The barrier recorded independently by the trusted operation and effect journal.
pub struct OriginalSenderStopBarrier<'a> {
    pub request: &'a SenderStopRequestV1,
    pub sequence: Generation,
    pub effects: &'a EffectJournalV1,
}

/// Evidence tied to the exact original request and its independent journal.
#[derive(Clone, Copy)]
pub struct VerifiedBarrier<'a> {
    request: &'a SenderStopRequestV1,
    sequence: Generation,
    effects: &'a EffectJournalV1,
}

impl<'a> VerifiedBarrier<'a> {
    pub fn verify(
        request: &SenderStopRequestV1,
        sequence: Generation,
        effects: &EffectJournalV1,
        original: OriginalSenderStopBarrier<'a>,
    ) -> Result<Self, SenderStopWriteError> {
        request.validate_for(original.request, &original.request.sender)?;
        original.effects.validate()?;
        if sequence != original.sequence || effects != original.effects {
            return Err(ProtocolError::EvidenceMismatch.into());
        }
        Ok(Self {
            request: original.request,
            sequence: original.sequence,
            effects: original.effects,
        })
    }

    fn matches(self, evidence: &SenderStopEvidence) -> bool {
        evidence.barrier.as_ref().is_some_and(|barrier| {
            barrier.sequence == self.sequence && &barrier.effects == self.effects
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SenderStopEvidence {
    request: SenderStopRequestV1,
    barrier: Option<Barrier>,
    receipt: Option<SenderStopReceiptV1>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Barrier {
    sequence: Generation,
    effects: EffectJournalV1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SenderStopWriteError {
    #[error(transparent)]
    Invalid(#[from] ProtocolError),
    #[error("sender stop evidence conflicts with retained evidence")]
    Conflict,
    #[error("sender stop predecessor is not confirmed")]
    MissingPredecessor,
    #[error("sender stop evidence exceeds capacity")]
    Capacity,
    #[error("sender stop write is pending visibility")]
    PendingVisibility,
    #[error("sender stop evidence could not be read")]
    PendingRead,
    #[error("sender stop envelope could not be verified")]
    PendingEvidence,
}

impl SenderStopEvidence {
    fn stage(&self) -> SenderStopStage {
        if self.receipt.is_some() {
            SenderStopStage::ReceiptRecorded
        } else if self.barrier.is_some() {
            SenderStopStage::BarrierRecorded
        } else {
            SenderStopStage::Requested
        }
    }

    fn validate(&self, original: &SenderStopRequestV1) -> Result<(), SenderStopWriteError> {
        self.request.validate_for(original, &original.sender)?;
        if let Some(barrier) = &self.barrier {
            barrier.effects.validate()?;
        }
        if let Some(receipt) = &self.receipt {
            let barrier = self
                .barrier
                .as_ref()
                .ok_or(ProtocolError::EvidenceMismatch)?;
            receipt.validate_for(
                original,
                &original.sender,
                barrier.sequence,
                &barrier.effects,
            )?;
        }
        Ok(())
    }

    pub fn request(&self) -> &SenderStopRequestV1 {
        &self.request
    }

    pub fn receipt(&self) -> Option<&SenderStopReceiptV1> {
        self.receipt.as_ref()
    }
}

struct Retained {
    evidence: SenderStopEvidence,
    ciphertext: Binary,
}

#[derive(Clone, Copy)]
pub enum SenderStopWrite<'a> {
    Request,
    Barrier(VerifiedBarrier<'a>),
    Receipt {
        receipt: &'a SenderStopReceiptV1,
        barrier: VerifiedBarrier<'a>,
    },
}

impl SenderStopWrite<'_> {
    fn stage(self) -> SenderStopStage {
        match self {
            Self::Request => SenderStopStage::Requested,
            Self::Barrier(_) => SenderStopStage::BarrierRecorded,
            Self::Receipt { .. } => SenderStopStage::ReceiptRecorded,
        }
    }

    fn validate_scope(self, request: &SenderStopRequestV1) -> Result<(), SenderStopWriteError> {
        let barrier = match self {
            Self::Request => return Ok(()),
            Self::Barrier(barrier) | Self::Receipt { barrier, .. } => barrier,
        };
        if barrier.request != request {
            return Err(ProtocolError::EvidenceMismatch.into());
        }
        Ok(())
    }

    fn matches(self, evidence: &SenderStopEvidence) -> bool {
        match self {
            Self::Request => true,
            Self::Barrier(barrier) => barrier.matches(evidence),
            Self::Receipt { receipt, barrier } => {
                barrier.matches(evidence) && evidence.receipt.as_ref() == Some(receipt)
            }
        }
    }
}

impl SenderStopRecords {
    /// Perform at most one logical write; uncertain results use the same key
    /// for readback even on another instance.
    pub async fn write(
        &self,
        keys: &MasterKeyRing,
        admitted: &AdmittedSenderStop<'_>,
        intent: SenderStopWrite<'_>,
    ) -> Result<SenderStopEvidence, SenderStopWriteError> {
        let original = &admitted.0;
        intent.validate_scope(original.request)?;
        let stage = intent.stage();
        let prior = self.read_evidence(keys, original).await?;
        let prior_revision = prior
            .as_ref()
            .map_or(0, |row| row.evidence.stage().revision());
        if prior_revision >= stage.revision() {
            return verify_match(prior.expect("revision proves presence").evidence, intent);
        }
        if prior_revision + 1 != stage.revision() {
            return Err(SenderStopWriteError::MissingPredecessor);
        }
        let mut next = prior.as_ref().map_or_else(
            || SenderStopEvidence {
                request: original.request.clone(),
                barrier: None,
                receipt: None,
            },
            |row| row.evidence.clone(),
        );
        match intent {
            SenderStopWrite::Request => {}
            SenderStopWrite::Barrier(barrier) => {
                next.barrier = Some(Barrier {
                    sequence: barrier.sequence,
                    effects: barrier.effects.clone(),
                });
            }
            SenderStopWrite::Receipt { receipt, barrier } => {
                if !barrier.matches(&next) {
                    return Err(SenderStopWriteError::Conflict);
                }
                next.receipt = Some(receipt.clone());
            }
        }
        next.validate(original.request)?;
        let plaintext =
            serde_json::to_vec(&next).map_err(|_| SenderStopWriteError::PendingEvidence)?;
        let ciphertext =
            seal::seal(keys, original.key.as_str(), stage, &plaintext).map_err(|e| match e {
                SealError::TooLarge => SenderStopWriteError::Capacity,
                _ => SenderStopWriteError::PendingEvidence,
            })?;
        let fields = doc! {
            "stage":stage.stored_name(),
            "revision":stage.revision(),
            "sealed_evidence":Binary {subtype:BinarySubtype::Generic, bytes:ciphertext},
        };
        let committed = tokio::time::timeout(Duration::from_secs(2), async {
            if let Some(prior) = prior {
                self.0
                    .update_one(
                        doc! {
                            "_id":original.key.as_str(), "schema_version":VERSION,
                            "stage":prior.evidence.stage().stored_name(), "revision":prior_revision,
                            "sealed_evidence":prior.ciphertext,
                        },
                        doc! {"$set":fields},
                    )
                    .write_concern(WriteConcern::majority())
                    .await
                    .map(|result| result.matched_count == 1)
            } else {
                let mut row = fields;
                row.insert("_id", original.key.as_str());
                row.insert("schema_version", VERSION);
                self.0
                    .insert_one(row)
                    .write_concern(WriteConcern::majority())
                    .await
                    .map(|_| true)
            }
        })
        .await;
        if matches!(committed, Ok(Ok(true))) {
            return Ok(next);
        }
        tracing::debug!(
            stage = stage.stored_name(),
            "sender stop write requires readback"
        );
        self.recover_original(keys, original, intent).await
    }

    /// Read back the original intent without issuing another application write.
    pub async fn recover(
        &self,
        keys: &MasterKeyRing,
        recovery: &SenderStopRecovery<'_>,
        intent: SenderStopWrite<'_>,
    ) -> Result<SenderStopEvidence, SenderStopWriteError> {
        intent.validate_scope(recovery.0.request)?;
        self.recover_original(keys, &recovery.0, intent).await
    }

    async fn recover_original(
        &self,
        keys: &MasterKeyRing,
        original: &OriginalSenderStop<'_>,
        intent: SenderStopWrite<'_>,
    ) -> Result<SenderStopEvidence, SenderStopWriteError> {
        crate::readback::bounded(
            || async {
                let Some(row) = self.read_evidence(keys, original).await? else {
                    return Ok(None);
                };
                if row.evidence.stage().revision() < intent.stage().revision() {
                    return Ok(None);
                }
                verify_match(row.evidence, intent).map(Some)
            },
            || SenderStopWriteError::PendingRead,
        )
        .await?
        .ok_or(SenderStopWriteError::PendingVisibility)
    }

    async fn read_evidence(
        &self,
        keys: &MasterKeyRing,
        original: &OriginalSenderStop<'_>,
    ) -> Result<Option<Retained>, SenderStopWriteError> {
        use super::RecordError;
        let row = tokio::time::timeout(Duration::from_secs(2), self.load(original.key.as_str()))
            .await
            .map_err(|_| SenderStopWriteError::PendingRead)?
            .map_err(|e| match e {
                RecordError::Malformed(_) => SenderStopWriteError::PendingEvidence,
                _ => SenderStopWriteError::PendingRead,
            })?;
        row.map(|row| {
            let bytes = seal::open(
                keys,
                original.key.as_str(),
                row.stage,
                row.revision,
                &row.sealed_evidence.bytes,
            )
            .map_err(|_| SenderStopWriteError::PendingEvidence)?;
            let evidence: SenderStopEvidence = serde_json::from_slice(&bytes)
                .map_err(|_| SenderStopWriteError::PendingEvidence)?;
            if evidence.stage() != row.stage
                || evidence.request.original_key().as_ref() != Ok(&original.key)
            {
                return Err(SenderStopWriteError::PendingEvidence);
            }
            if &evidence.request != original.request {
                return Err(SenderStopWriteError::Conflict);
            }
            evidence
                .validate(original.request)
                .map_err(|_| SenderStopWriteError::PendingEvidence)?;
            Ok(Retained {
                evidence,
                ciphertext: row.sealed_evidence,
            })
        })
        .transpose()
    }
}

fn verify_match(
    evidence: SenderStopEvidence,
    intent: SenderStopWrite<'_>,
) -> Result<SenderStopEvidence, SenderStopWriteError> {
    if intent.matches(&evidence) {
        Ok(evidence)
    } else {
        Err(SenderStopWriteError::Conflict)
    }
}
