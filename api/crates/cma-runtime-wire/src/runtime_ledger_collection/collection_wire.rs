//! Serde transport projections for the plain, checked collection records.

use super::*;
use serde::{Deserialize, Serialize};

// The borrowed encoder and owned decoder preserve the field names, order and
// required-field policy of the existing wire records. Borrowing avoids copying
// the potentially large evidence buffer during serialization.
macro_rules! wire_record {
    ($public:ident, $owned:ident, $borrowed:ident, $label:literal, {$($field:ident : $ty:ty),+ $(,)?}) => {
        #[derive(Deserialize)]
        #[serde(rename = $label, deny_unknown_fields)]
        struct $owned { $( $field: $ty, )+ }

        #[derive(Serialize)]
        #[serde(rename = $label)]
        struct $borrowed<'a> { $( $field: &'a $ty, )+ }

        impl Serialize for $public {
            // formal: blocked — Emit all wire fields in their retained order. | Serde boundary | The generated Serde serializer owns the field and tag encoding. | wire_workspace::collection_decoders_keep_tag_and_field_refusals
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                $borrowed { $( $field: &self.$field, )+ }.serialize(serializer)
            }
        }

        impl<'de> Deserialize<'de> for $public {
            // formal: blocked — Decode the retained wire field grammar and preserve every decoded field. | Serde boundary | Serde's generated visitor implements field dispatch, duplicate and unknown field refusals. | wire_workspace::collection_decoders_keep_tag_and_field_refusals
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let wire = $owned::deserialize(deserializer)?;
                Ok(Self { $( $field: wire.$field, )+ })
            }
        }
    };
}

wire_record!(LedgerCandidatePageV1, CandidatePageWire, CandidatePageRef, "LedgerCandidatePageV1", {
    format: String,
    binding: LedgerBindingV1,
    active_revision: u64,
    cursor: Option<String>,
    next_cursor: Option<String>,
    groups: Vec<CollectionGroup>,
    complete: bool,
});
wire_record!(CollectionRequest, CollectionRequestWire, CollectionRequestRef, "CollectionRequest", {
    format: String,
    operation_id: String,
    binding: LedgerBindingV1,
    active_revision: u64,
    page_sha256: String,
    groups: Vec<CollectionGroup>,
});
wire_record!(LedgerResourceRevisionV1, ResourceRevisionWire, ResourceRevisionRef, "LedgerResourceRevisionV1", {
    resource_sha256: String,
    revision: u64,
});
wire_record!(LedgerGroupAuthorityV1, GroupAuthorityWire, GroupAuthorityRef, "LedgerGroupAuthorityV1", {
    format: String,
    binding: LedgerBindingV1,
    group_key: String,
    sandbox_revision: u64,
    resource_revisions: Vec<LedgerResourceRevisionV1>,
    observed_at: String,
    observation_sha256: String,
    decision: LedgerGroupDecisionV1,
    evidence_reference: String,
});
wire_record!(LedgerGroupEvidenceV1, GroupEvidenceWire, GroupEvidenceRef, "LedgerGroupEvidenceV1", {
    format: String,
    request_sha256: String,
    binding_sha256: String,
    group_key: String,
    sandbox_revision: u64,
    resource_revisions: Vec<LedgerResourceRevisionV1>,
    source_sha256: String,
    observed_at: String,
    decision: LedgerGroupDecisionV1,
});
wire_record!(CollectionObservation, CollectionObservationWire, CollectionObservationRef, "CollectionObservation", {
    format: String,
    request_sha256: String,
    groups: Vec<LedgerGroupAuthorityV1>,
    evidence: Vec<Vec<u8>>,
    dependencies_read: u64,
    source_bytes: u64,
});

#[derive(Deserialize)]
#[serde(
    rename = "CollectionGroup",
    tag = "kind",
    rename_all = "snake_case",
    deny_unknown_fields
)]
enum GroupWire {
    Agent { agent_id: String },
    Worktree { workspace: String, name: String },
}

#[derive(Serialize)]
#[serde(
    rename = "CollectionGroup",
    tag = "kind",
    rename_all = "snake_case",
    deny_unknown_fields
)]
enum GroupRef<'a> {
    Agent { agent_id: &'a str },
    Worktree { workspace: &'a str, name: &'a str },
}

impl Serialize for CollectionGroup {
    // formal: blocked — Emit the corresponding group variant and its unchanged identifiers. | Serde boundary | The generated Serde serializer owns the field and tag encoding. | wire_workspace::collection_decoders_keep_tag_and_field_refusals
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let wire = match self {
            Self::Agent { agent_id } => GroupRef::Agent { agent_id },
            Self::Worktree { workspace, name } => GroupRef::Worktree { workspace, name },
        };
        wire.serialize(serializer)
    }
}
impl<'de> Deserialize<'de> for CollectionGroup {
    // formal: blocked — Decode the exact group variant and identifiers. | Serde boundary | Serde's generated tagged-enum visitor controls field dispatch and rejects unknown fields. | wire_workspace::collection_decoders_keep_tag_and_field_refusals
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match GroupWire::deserialize(deserializer)? {
            GroupWire::Agent { agent_id } => Self::Agent { agent_id },
            GroupWire::Worktree { workspace, name } => Self::Worktree { workspace, name },
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "LedgerGroupDecisionV1", rename_all = "snake_case")]
enum GroupDecisionWire {
    SettledDeleted,
    RetainLive,
    RetainUnknown,
}
impl Serialize for LedgerGroupDecisionV1 {
    // formal: blocked — Emit the corresponding fixed decision tag. | Serde boundary | The generated Serde serializer owns the field and tag encoding. | wire_workspace::collection_decoders_keep_tag_and_field_refusals
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let wire = match self {
            Self::SettledDeleted => GroupDecisionWire::SettledDeleted,
            Self::RetainLive => GroupDecisionWire::RetainLive,
            Self::RetainUnknown => GroupDecisionWire::RetainUnknown,
        };
        wire.serialize(serializer)
    }
}
impl<'de> Deserialize<'de> for LedgerGroupDecisionV1 {
    // formal: blocked — Decode exactly the three retained decision tags. | Serde boundary | Serde's generated enum visitor rejects unknown spellings and invalid shapes. | wire_workspace::collection_decoders_keep_tag_and_field_refusals
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match GroupDecisionWire::deserialize(deserializer)? {
            GroupDecisionWire::SettledDeleted => Self::SettledDeleted,
            GroupDecisionWire::RetainLive => Self::RetainLive,
            GroupDecisionWire::RetainUnknown => Self::RetainUnknown,
        })
    }
}
