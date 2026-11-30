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
pub struct AdmittedSenderStop<'a> {
    request: &'a SenderStopRequestV1,
    sender: &'a SenderIdentityV1,
    key: Digest,
}

impl<'a> AdmittedSenderStop<'a> {
    pub fn verify(
        request: &SenderStopRequestV1,
        expected: &'a SenderStopRequestV1,
        authenticated: &'a SenderIdentityV1,
    ) -> Result<Self, SenderStopWriteError> {
        request.validate_for(expected, authenticated)?;
        Ok(Self {
            request: expected,
            sender: authenticated,
            key: expected.original_key()?,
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

    fn validate(&self, admitted: &AdmittedSenderStop<'_>) -> Result<(), SenderStopWriteError> {
        self.request
            .validate_for(admitted.request, admitted.sender)?;
        if let Some(barrier) = &self.barrier {
            barrier.effects.validate()?;
        }
        if let Some(receipt) = &self.receipt {
            let barrier = self
                .barrier
                .as_ref()
                .ok_or(ProtocolError::EvidenceMismatch)?;
            receipt.validate_for(
                admitted.request,
                admitted.sender,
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
    Barrier {
        sequence: Generation,
        effects: &'a EffectJournalV1,
    },
    Receipt(&'a SenderStopReceiptV1),
}

impl SenderStopWrite<'_> {
    fn stage(self) -> SenderStopStage {
        match self {
            Self::Request => SenderStopStage::Requested,
            Self::Barrier { .. } => SenderStopStage::BarrierRecorded,
            Self::Receipt(_) => SenderStopStage::ReceiptRecorded,
        }
    }

    fn matches(self, evidence: &SenderStopEvidence) -> bool {
        match self {
            Self::Request => true,
            Self::Barrier { sequence, effects } => evidence
                .barrier
                .as_ref()
                .is_some_and(|barrier| barrier.sequence == sequence && &barrier.effects == effects),
            Self::Receipt(receipt) => evidence.receipt.as_ref() == Some(receipt),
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
        let stage = intent.stage();
        let prior = self.read_evidence(keys, admitted).await?;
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
                request: admitted.request.clone(),
                barrier: None,
                receipt: None,
            },
            |row| row.evidence.clone(),
        );
        match intent {
            SenderStopWrite::Request => {}
            SenderStopWrite::Barrier { sequence, effects } => {
                next.barrier = Some(Barrier {
                    sequence,
                    effects: effects.clone(),
                });
            }
            SenderStopWrite::Receipt(receipt) => next.receipt = Some(receipt.clone()),
        }
        next.validate(admitted)?;
        let plaintext =
            serde_json::to_vec(&next).map_err(|_| SenderStopWriteError::PendingEvidence)?;
        let ciphertext =
            seal::seal(keys, admitted.key.as_str(), stage, &plaintext).map_err(|e| match e {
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
                            "_id":admitted.key.as_str(), "schema_version":VERSION,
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
                row.insert("_id", admitted.key.as_str());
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
        self.recover(keys, admitted, intent).await
    }

    /// Read back the original intent without issuing another application write.
    pub async fn recover(
        &self,
        keys: &MasterKeyRing,
        admitted: &AdmittedSenderStop<'_>,
        intent: SenderStopWrite<'_>,
    ) -> Result<SenderStopEvidence, SenderStopWriteError> {
        crate::readback::bounded(
            || async {
                let Some(row) = self.read_evidence(keys, admitted).await? else {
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
        admitted: &AdmittedSenderStop<'_>,
    ) -> Result<Option<Retained>, SenderStopWriteError> {
        use super::RecordError;
        let row = tokio::time::timeout(Duration::from_secs(2), self.load(admitted.key.as_str()))
            .await
            .map_err(|_| SenderStopWriteError::PendingRead)?
            .map_err(|e| match e {
                RecordError::Malformed(_) => SenderStopWriteError::PendingEvidence,
                _ => SenderStopWriteError::PendingRead,
            })?;
        row.map(|row| {
            let bytes = seal::open(
                keys,
                admitted.key.as_str(),
                row.stage,
                row.revision,
                &row.sealed_evidence.bytes,
            )
            .map_err(|_| SenderStopWriteError::PendingEvidence)?;
            let evidence: SenderStopEvidence = serde_json::from_slice(&bytes)
                .map_err(|_| SenderStopWriteError::PendingEvidence)?;
            if evidence.stage() != row.stage
                || evidence.request.original_key().as_ref() != Ok(&admitted.key)
            {
                return Err(SenderStopWriteError::PendingEvidence);
            }
            if &evidence.request != admitted.request {
                return Err(SenderStopWriteError::Conflict);
            }
            evidence
                .validate(admitted)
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
