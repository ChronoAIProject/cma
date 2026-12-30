//! Statement updates for measured coverage and retained holds.
use super::records::{FactHead, MeasuredStream};
use crate::{
    completeness_contract::{Basis, Contribution, FactRef, Number, Position, Statement},
    usage_export::{
        measured_completeness_rules::measured_statement_coordinates,
        measured_statement_state::measured_statement_data, EvidenceError,
    },
};

// formal: core — The retained Serde records supply the position and fact fields. measured_statement_coordinates validates revision and digest presence. | measured_usage::measured_staging_preserves_statement_coordinates
pub fn measured_statement(
    statement: Statement,
    contributions: Vec<Contribution>,
    stream: &MeasuredStream,
    head: &FactHead,
    mapping_revision: i64,
) -> Result<Statement, EvidenceError> {
    let coordinates =
        measured_statement_coordinates(mapping_revision, stream.previous_digest.as_deref())?;
    let position = Position {
        basis: Basis::Measured,
        stream_id: stream.id.clone(),
        sequence: Number(stream.sequence),
        digest: coordinates.previous_digest.to_owned(),
    };
    let fact = FactRef {
        stream_id: stream.id.clone(),
        fact_id: head.fact_id.clone(),
        event_id: head.event_id.clone(),
        event_digest: head.digest.clone(),
        evidence_revision: Number(head.revision),
    };
    Ok(measured_statement_data(
        statement,
        contributions,
        coordinates.mapping_revision,
        position,
        fact,
    ))
}
