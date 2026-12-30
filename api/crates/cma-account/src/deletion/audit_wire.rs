//! Serde representation of the account receipt's audit fields.

use super::{ErasureBlock, ErasureFailureCode};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Serialize, Deserialize)]
#[serde(rename = "ErasureFailureCode", rename_all = "snake_case")]
enum ErasureFailureCodeWire {
    Unavailable,
    RateLimited,
    PermissionDenied,
    Unsupported,
    InvalidResponse,
}

impl Serialize for ErasureFailureCode {
    // formal: blocked — The Serde Serializer applies the original named wire fields and tags. | lease_and_audit_keep_the_existing_serde_layout
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let wire = match self {
            Self::Unavailable => ErasureFailureCodeWire::Unavailable,
            Self::RateLimited => ErasureFailureCodeWire::RateLimited,
            Self::PermissionDenied => ErasureFailureCodeWire::PermissionDenied,
            Self::Unsupported => ErasureFailureCodeWire::Unsupported,
            Self::InvalidResponse => ErasureFailureCodeWire::InvalidResponse,
        };
        wire.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ErasureFailureCode {
    // formal: blocked — The Serde Deserializer restores the original wire fields and tags. | lease_and_audit_keep_the_existing_serde_layout
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match ErasureFailureCodeWire::deserialize(deserializer)? {
            ErasureFailureCodeWire::Unavailable => Self::Unavailable,
            ErasureFailureCodeWire::RateLimited => Self::RateLimited,
            ErasureFailureCodeWire::PermissionDenied => Self::PermissionDenied,
            ErasureFailureCodeWire::Unsupported => Self::Unsupported,
            ErasureFailureCodeWire::InvalidResponse => Self::InvalidResponse,
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "ErasureBlock", tag = "kind", rename_all = "snake_case")]
enum ErasureBlockWire<Text, Classes> {
    OwnerAuthorityUnavailable,
    /// Permanent bounded-input refusal; isolate the attributed cohort member.
    CapacityExceeded {
        class: Text,
        limit: u64,
    },
    /// The attributed record requires repair of its ownership evidence.
    CorruptRecord {
        collection: Text,
    },
    /// Retained reference refusal accepted when reading persisted receipts and events.
    RetainedReferencePending {
        collection: Text,
    },
    /// A reference that requires identity redaction before account erasure can proceed.
    IdentityRedactionPending {
        collection: Text,
    },
    RetirementArchiveHold {
        sandbox_id: Text,
    },
    SandboxRetirementFailed {
        sandbox_id: Text,
    },
    HomeNotFinal {
        sandbox_id: Text,
    },
    ObjectStoreRefused {
        reason: ErasureFailureCode,
    },
    BillingSettlementPending,
    /// A name from the static erasure catalog, never caller-supplied text.
    UnsupportedResidue {
        collection: Text,
    },
    /// Static residue class names supplied by the reconciler.
    ResidueFound {
        classes: Classes,
    },
    /// The record engine needs operator intervention for the whole cohort,
    /// such as a missing or mismatched transaction drain qualification. A
    /// static reason name, never caller-supplied text.
    CohortInterventionRequired {
        reason: Text,
    },
}

impl Serialize for ErasureBlock {
    // formal: blocked — The Serde Serializer applies the original named wire fields and tags. | lease_and_audit_keep_the_existing_serde_layout
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let wire = match self {
            Self::OwnerAuthorityUnavailable => ErasureBlockWire::OwnerAuthorityUnavailable,
            Self::CapacityExceeded { class, limit } => ErasureBlockWire::CapacityExceeded {
                class: class.as_str(),
                limit: *limit,
            },
            Self::CorruptRecord { collection } => ErasureBlockWire::CorruptRecord {
                collection: collection.as_str(),
            },
            Self::RetainedReferencePending { collection } => {
                ErasureBlockWire::RetainedReferencePending {
                    collection: collection.as_str(),
                }
            }
            Self::IdentityRedactionPending { collection } => {
                ErasureBlockWire::IdentityRedactionPending {
                    collection: collection.as_str(),
                }
            }
            Self::RetirementArchiveHold { sandbox_id } => ErasureBlockWire::RetirementArchiveHold {
                sandbox_id: sandbox_id.as_str(),
            },
            Self::SandboxRetirementFailed { sandbox_id } => {
                ErasureBlockWire::SandboxRetirementFailed {
                    sandbox_id: sandbox_id.as_str(),
                }
            }
            Self::HomeNotFinal { sandbox_id } => ErasureBlockWire::HomeNotFinal {
                sandbox_id: sandbox_id.as_str(),
            },
            Self::ObjectStoreRefused { reason } => {
                ErasureBlockWire::ObjectStoreRefused { reason: *reason }
            }
            Self::BillingSettlementPending => ErasureBlockWire::BillingSettlementPending,
            Self::UnsupportedResidue { collection } => ErasureBlockWire::UnsupportedResidue {
                collection: collection.as_str(),
            },
            Self::ResidueFound { classes } => ErasureBlockWire::ResidueFound { classes },
            Self::CohortInterventionRequired { reason } => {
                ErasureBlockWire::CohortInterventionRequired {
                    reason: reason.as_str(),
                }
            }
        };
        wire.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ErasureBlock {
    // formal: blocked — The Serde Deserializer restores the original wire fields and tags. | lease_and_audit_keep_the_existing_serde_layout
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(
            match ErasureBlockWire::<String, Vec<String>>::deserialize(deserializer)? {
                ErasureBlockWire::OwnerAuthorityUnavailable => Self::OwnerAuthorityUnavailable,
                ErasureBlockWire::CapacityExceeded { class, limit } => {
                    Self::CapacityExceeded { class, limit }
                }
                ErasureBlockWire::CorruptRecord { collection } => {
                    Self::CorruptRecord { collection }
                }
                ErasureBlockWire::RetainedReferencePending { collection } => {
                    Self::RetainedReferencePending { collection }
                }
                ErasureBlockWire::IdentityRedactionPending { collection } => {
                    Self::IdentityRedactionPending { collection }
                }
                ErasureBlockWire::RetirementArchiveHold { sandbox_id } => {
                    Self::RetirementArchiveHold { sandbox_id }
                }
                ErasureBlockWire::SandboxRetirementFailed { sandbox_id } => {
                    Self::SandboxRetirementFailed { sandbox_id }
                }
                ErasureBlockWire::HomeNotFinal { sandbox_id } => Self::HomeNotFinal { sandbox_id },
                ErasureBlockWire::ObjectStoreRefused { reason } => {
                    Self::ObjectStoreRefused { reason }
                }
                ErasureBlockWire::BillingSettlementPending => Self::BillingSettlementPending,
                ErasureBlockWire::UnsupportedResidue { collection } => {
                    Self::UnsupportedResidue { collection }
                }
                ErasureBlockWire::ResidueFound { classes } => Self::ResidueFound { classes },
                ErasureBlockWire::CohortInterventionRequired { reason } => {
                    Self::CohortInterventionRequired { reason }
                }
            },
        )
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "ErasureEventKind", tag = "kind", rename_all = "snake_case")]
enum ErasureEventKindWire<Counts, Block> {
    Started,
    Completed { counts: Counts },
    Retried { failure: ErasureFailureCode },
    Blocked { reason: Block },
    Rearmed,
}

impl Serialize for super::ErasureEventKind {
    // formal: blocked — Serde writes the tags and payloads selected by the work_policy audit transitions. | erasure_transitions_write_exact_audits_and_refuse_atomically
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let wire = match self {
            Self::Started => ErasureEventKindWire::Started,
            Self::Completed { counts } => ErasureEventKindWire::Completed { counts },
            Self::Retried { failure } => ErasureEventKindWire::Retried { failure: *failure },
            Self::Blocked { reason } => ErasureEventKindWire::Blocked { reason },
            Self::Rearmed => ErasureEventKindWire::Rearmed,
        };
        wire.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for super::ErasureEventKind {
    // formal: blocked — Serde decodes the original audit tag and its fields. | erasure_transitions_write_exact_audits_and_refuse_atomically
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match ErasureEventKindWire::deserialize(deserializer)? {
            ErasureEventKindWire::Started => Self::Started,
            ErasureEventKindWire::Completed { counts } => Self::Completed { counts },
            ErasureEventKindWire::Retried { failure } => Self::Retried { failure },
            ErasureEventKindWire::Blocked { reason } => Self::Blocked { reason },
            ErasureEventKindWire::Rearmed => Self::Rearmed,
        })
    }
}
