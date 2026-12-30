//! Checked command lookup, cancellation receipts and retained cutoff evidence.

use layer2_core::{
    operation_keys::DeterministicKeyTree,
    sandbox::agent_io::{
        AdmittedAgentCommand, AgentCommand, AgentResponseStatus, CommandLedgerError,
        TargetedControlBinding,
    },
};
use mongodb::{bson::Document, Collection};
use std::{future::Future, pin::Pin};

pub mod rules;
pub use rules::Lookup;

pub type CutoffVerification<'a> =
    Pin<Box<dyn Future<Output = Result<(), CommandLedgerError>> + Send + 'a>>;

// formal: core — Encode the original stored key fields in their original order. | command_lookup::rules::filter_plan
pub fn filter(lookup: Lookup<'_>) -> Document {
    let plan = rules::filter_plan(lookup);
    let mut filter = Document::new();
    filter.insert(plan.primary.0, plan.primary.1);
    if let Some((field, value)) = plan.secondary {
        filter.insert(field, value);
    }
    filter
}

// formal: core — Query the exact selector and preserve the driver's unavailable result. | command_lookup::rules::filter_plan
pub async fn find(
    collection: &Collection<Document>,
    lookup: Lookup<'_>,
) -> Result<Option<Document>, CommandLedgerError> {
    collection
        .find_one(filter(lookup))
        .await
        .map_err(|_| CommandLedgerError::Unavailable)
}

// formal: core — Decode the original record, validate its cancellation sidecar and, when needed, verify the retained cutoff before returning it. | command_lookup::rules::cancellation_presence | command_lookup::rules::outcome_plan | command_lookup::rules::cutoff_matches
pub async fn read_checked<C: Sync>(
    row: &Document,
    schema_version: i64,
    context: &C,
    current_recheck: fn(&Document) -> bool,
    verify_cutoff: for<'a> fn(
        &'a C,
        &'a AdmittedAgentCommand,
        &'a TargetedControlBinding,
        &'a Document,
    ) -> CutoffVerification<'a>,
) -> Result<AdmittedAgentCommand, CommandLedgerError> {
    let command = crate::command_records::read(row, schema_version)?;
    if let Some((binding, authority)) = read_turn_cancel(row, &command, current_recheck)? {
        if let Some(outcome) = saved_outcome(row, &command, &binding, &authority)? {
            verify_cutoff(context, &command, &binding, outcome).await?;
        }
    }
    Ok(command)
}

pub struct TurnCancelAuthority<'a> {
    pub operation_key: &'a str,
    pub runtime_generation: u64,
}

// formal: core — Inspect the existing park only for a historical row without a cancellation or cutoff sidecar. | command_lookup::rules::cancellation_presence | command_lookup::rules::authority_matches
pub fn read_turn_cancel<'a>(
    row: &'a Document,
    control: &AdmittedAgentCommand,
    current_recheck: fn(&Document) -> bool,
) -> Result<Option<(TargetedControlBinding, TurnCancelAuthority<'a>)>, CommandLedgerError> {
    let cancel = row.contains_key("turn_cancel");
    let outcome = row.contains_key("turn_cancel_outcome");
    match rules::cancellation_presence(cancel, outcome, !cancel && !outcome && current_recheck(row))
    {
        rules::Sidecar::Absent => return Ok(None),
        rules::Sidecar::Corrupt => return Err(CommandLedgerError::Corrupt),
        rules::Sidecar::Validate => {}
    }
    let binding = binding(row)?.ok_or(CommandLedgerError::Corrupt)?;
    let authority = validate_cancel_receipt(row, control, &binding)?;
    Ok(Some((binding, authority)))
}

// formal: core — Preserve the warning for a completed Stop with a missing or malformed cutoff. | command_lookup::rules::outcome_plan | command_lookup::rules::cutoff_matches
pub fn saved_outcome<'a>(
    row: &'a Document,
    control: &AdmittedAgentCommand,
    binding: &TargetedControlBinding,
    authority: &TurnCancelAuthority<'_>,
) -> Result<Option<&'a Document>, CommandLedgerError> {
    let field = match row.get("turn_cancel_outcome") {
        None => rules::OutcomeField::Missing,
        Some(mongodb::bson::Bson::Document(_)) => rules::OutcomeField::Document,
        Some(_) => rules::OutcomeField::Malformed,
    };
    match rules::outcome_plan(control.status == AgentResponseStatus::Completed, field) {
        rules::OutcomePlan::Absent => return Ok(None),
        rules::OutcomePlan::Unexpected => return Err(CommandLedgerError::Corrupt),
        rules::OutcomePlan::Repair => {
            tracing::warn!(command_id = %binding.command_id, "Completed Stop Response requires cutoff repair");
            return Err(CommandLedgerError::Corrupt);
        }
        rules::OutcomePlan::Validate => {}
    }
    let outcome = row
        .get_document("turn_cancel_outcome")
        .map_err(|_| CommandLedgerError::Corrupt)?;
    let positive = |field| {
        outcome
            .get_i64(field)
            .ok()
            .and_then(|v| u64::try_from(v).ok())
    };
    if !rules::cutoff_matches(
        rules::ExpectedCutoff {
            operation: authority.operation_key,
            turn: binding.turn_sequence,
            generation: authority.runtime_generation,
            admitted: control.receipt.event_cursor,
            dispatched: control
                .work
                .dispatch
                .as_ref()
                .map(|dispatch| dispatch.operation_sequence),
            observed: control
                .work
                .observation
                .as_ref()
                .map(|observation| observation.event_cursor),
        },
        rules::OutcomeEvidence {
            operation: outcome.get_str("op_id").ok(),
            fence: positive("op_fence"),
            cursor: positive("event_cursor"),
            turn: positive("turn_sequence"),
            generation: positive("runtime_generation"),
            valid_time: outcome
                .get_str("at")
                .ok()
                .and_then(layer2_core::seconds_from_rfc3339)
                .is_some(),
        },
    ) {
        return Err(CommandLedgerError::Corrupt);
    }
    Ok(Some(outcome))
}

// formal: blocked — MongoDB BSON and Serde decode the stored targeted-control binding.
pub fn binding(document: &Document) -> Result<Option<TargetedControlBinding>, CommandLedgerError> {
    document
        .get("explicit_control")
        .map(|value| {
            mongodb::bson::deserialize_from_bson(value.clone())
                .map_err(|_| CommandLedgerError::Corrupt)
        })
        .transpose()
}

// formal: core — Decode the original positive and deterministic authority fields. | command_lookup::rules::positive_coordinate | command_lookup::rules::authority_matches
fn validate_cancel_receipt<'a>(
    document: &'a Document,
    record: &layer2_core::sandbox::agent_io::AdmittedAgentCommand,
    binding: &TargetedControlBinding,
) -> Result<TurnCancelAuthority<'a>, CommandLedgerError> {
    let value = document
        .get("turn_cancel")
        .ok_or(CommandLedgerError::Corrupt)?;
    binding.validate(record)?;
    let cancel = value.as_document().ok_or(CommandLedgerError::Corrupt)?;
    let positive = |field| {
        rules::positive_coordinate(cancel.get_i64(field).ok()).ok_or(CommandLedgerError::Corrupt)
    };
    let fence = positive("fence")?;
    let generation = positive("runtime_generation")?;
    let effect = DeterministicKeyTree::new(
        record.receipt.envelope.agent_id.as_str(),
        binding.command_id.as_str(),
        fence,
    )
    .supervisor_operation_key("cancel_turn");
    if !rules::authority_matches(
        rules::ExpectedCancel {
            turn: binding.turn_sequence,
            deadline: record.queue_deadline.as_str(),
            operation: effect.as_str(),
            generation,
        },
        rules::CancelEvidence {
            interrupt: matches!(record.receipt.envelope.command, AgentCommand::Interrupt),
            turn: positive("turn_sequence").ok(),
            deadline: cancel.get_str("deadline").ok(),
            operation: cancel.get_str("op_key").ok(),
            dispatch_generation: record
                .work
                .dispatch
                .as_ref()
                .map(|dispatch| dispatch.runtime_generation),
        },
    ) {
        return Err(CommandLedgerError::Corrupt);
    }
    Ok(TurnCancelAuthority {
        operation_key: cancel
            .get_str("op_key")
            .map_err(|_| CommandLedgerError::Corrupt)?,
        runtime_generation: generation,
    })
}
