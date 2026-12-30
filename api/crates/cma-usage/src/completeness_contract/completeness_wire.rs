//! Serde projections for the statement data used by the validator.

use super::*;

#[derive(Serialize, Deserialize)]
#[serde(remote = "Basis", rename = "Basis")]
#[serde(rename_all = "snake_case")]
enum BasisWire {
    Allocated,
    Measured,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Dimension", rename = "Dimension")]
#[serde(rename_all = "snake_case")]
enum DimensionWire {
    Cpu,
    Memory,
    Disk,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Interval", rename = "Interval")]
#[serde(deny_unknown_fields)]
struct IntervalWire {
    start_ms: Number,
    end_ms: Number,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Resource", rename = "Resource")]
#[serde(deny_unknown_fields)]
struct ResourceWire {
    id: String,
    generation: String,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Owner", rename = "Owner")]
#[serde(deny_unknown_fields)]
struct OwnerWire {
    issuer: String,
    subject: String,
    kind: String,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Boundary", rename = "Boundary")]
#[serde(rename_all = "snake_case")]
enum BoundaryWire {
    Minute,
    Birth,
    EpochStart,
    Retirement,
    EpochEnd,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Position", rename = "Position")]
#[serde(deny_unknown_fields)]
struct PositionWire {
    basis: Basis,
    stream_id: String,
    sequence: Number,
    digest: String,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "LifecycleSlice", rename = "LifecycleSlice")]
#[serde(deny_unknown_fields)]
struct LifecycleSliceWire {
    interval: Interval,
    source_revision: Number,
    source_digest: String,
    compute: Option<Resource>,
    home: Option<Resource>,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "ContributionKind", rename = "ContributionKind")]
#[serde(rename_all = "snake_case")]
enum ContributionKindWire {
    Lifecycle,
    Residual,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Coverage", rename = "Coverage")]
#[serde(rename_all = "snake_case")]
enum CoverageWire {
    Observed,
    ObservedZero,
    Partial,
    Missing,
    Estimated,
    Unresolved,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "FactRef", rename = "FactRef")]
#[serde(deny_unknown_fields)]
struct FactRefWire {
    stream_id: String,
    fact_id: String,
    event_id: String,
    event_digest: String,
    evidence_revision: Number,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Contribution", rename = "Contribution")]
#[serde(deny_unknown_fields)]
struct ContributionWire {
    dimension: Dimension,
    resource: Resource,
    interval: Interval,
    kind: ContributionKind,
    binding_revisions: Vec<Number>,
    facts: Vec<String>,
    coverage: Coverage,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Statement", rename = "Statement")]
#[serde(deny_unknown_fields)]
struct StatementWire {
    schema_version: u8,
    statement_id: String,
    revision: Number,
    previous_statement_digest: Option<String>,
    producer_namespace: String,
    sandbox_id: String,
    source_epoch: String,
    owner: Owner,
    basis: Basis,
    minute_start_ms: Number,
    scope: Interval,
    start_boundary: Boundary,
    end_boundary: Boundary,
    capture_revision: Number,
    projected_revision: Number,
    capture_through_ms: Number,
    measured_mapping_revision: Option<Number>,
    producer_hold: Option<String>,
    positions: Vec<Position>,
    timeline: Vec<LifecycleSlice>,
    facts: Vec<FactRef>,
    contributions: Vec<Contribution>,
}

macro_rules! wire_codec {
    ($name:ident, $wire:ident) => {
        impl Serialize for $name {
            // formal: blocked — Serde remote derive supplies the wire conversion. This method delegates to the serializer or deserializer. | completeness_contract::completeness_statement_manifest_and_contract
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                $wire::serialize(self, serializer)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            // formal: blocked — Serde remote derive supplies the wire conversion. This method delegates to the serializer or deserializer. | completeness_contract::completeness_statement_manifest_and_contract
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                $wire::deserialize(deserializer)
            }
        }
    };
}

wire_codec!(Basis, BasisWire);
wire_codec!(Dimension, DimensionWire);
wire_codec!(Interval, IntervalWire);
wire_codec!(Resource, ResourceWire);
wire_codec!(Owner, OwnerWire);
wire_codec!(Boundary, BoundaryWire);
wire_codec!(Position, PositionWire);
wire_codec!(LifecycleSlice, LifecycleSliceWire);
wire_codec!(ContributionKind, ContributionKindWire);
wire_codec!(Coverage, CoverageWire);
wire_codec!(FactRef, FactRefWire);
wire_codec!(Contribution, ContributionWire);
wire_codec!(Statement, StatementWire);
