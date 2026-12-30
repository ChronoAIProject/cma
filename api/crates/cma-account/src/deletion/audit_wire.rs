//! Serde representation of the account receipt's audit fields.

use super::{ErasureBlock, ErasureFailureCode};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "ErasureFailureCode",
    rename = "ErasureFailureCode",
    rename_all = "snake_case"
)]
enum ErasureFailureCodeWire {
    Unavailable,
    RateLimited,
    PermissionDenied,
    Unsupported,
    InvalidResponse,
}

impl Serialize for ErasureFailureCode {
    // formal: blocked — The Serde Serializer applies the original named wire fields and tags.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ErasureFailureCodeWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for ErasureFailureCode {
    // formal: blocked — The Serde Deserializer restores the original wire fields and tags.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        ErasureFailureCodeWire::deserialize(deserializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "ErasureBlock",
    rename = "ErasureBlock",
    tag = "kind",
    rename_all = "snake_case"
)]
enum ErasureBlockWire {
    OwnerAuthorityUnavailable,
    /// Permanent bounded-input refusal; isolate the attributed cohort member.
    CapacityExceeded {
        class: String,
        limit: u64,
    },
    /// The attributed record requires repair of its ownership evidence.
    CorruptRecord {
        collection: String,
    },
    /// Retained reference refusal accepted when reading persisted receipts and events.
    RetainedReferencePending {
        collection: String,
    },
    /// A reference that requires identity redaction before account erasure can proceed.
    IdentityRedactionPending {
        collection: String,
    },
    RetirementArchiveHold {
        sandbox_id: String,
    },
    SandboxRetirementFailed {
        sandbox_id: String,
    },
    HomeNotFinal {
        sandbox_id: String,
    },
    ObjectStoreRefused {
        reason: ErasureFailureCode,
    },
    BillingSettlementPending,
    /// A name from the static erasure catalog, never caller-supplied text.
    UnsupportedResidue {
        collection: String,
    },
    /// Static residue class names supplied by the reconciler.
    ResidueFound {
        classes: Vec<String>,
    },
    /// The record engine needs operator intervention for the whole cohort,
    /// such as a missing or mismatched transaction drain qualification. A
    /// static reason name, never caller-supplied text.
    CohortInterventionRequired {
        reason: String,
    },
}

impl Serialize for ErasureBlock {
    // formal: blocked — The Serde Serializer applies the original named wire fields and tags.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ErasureBlockWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for ErasureBlock {
    // formal: blocked — The Serde Deserializer restores the original wire fields and tags.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        ErasureBlockWire::deserialize(deserializer)
    }
}
