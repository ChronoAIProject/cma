//! Settle several commands of one Agent from one source.
use super::rules::{audit_mode, audit_outcome, AuditMode, AuditOutcome, EvidenceFailure};
use super::*;
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_segments::read_observation::ReadPort;

/// Plan point reads against one Agent's immutable snapshot. The selected tail
/// rows are shared only inside this call, after the original range proof.
// formal: core — Certify each command of one audit on one snapshot. | MongoDB driver | Plan all commands first, read the active tail once for their selected rows and keep each result in order. | agent_log_segments::command_evidence::rules::audit_outcome
pub async fn read_for_audit<'a, A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    source: &EvidenceSource,
    mut commands: impl ExactSizeIterator<Item = &'a AdmittedAgentCommand>,
    session: &mut ClientSession,
) -> Result<Vec<Result<CommandEvidence>>> {
    let mode = audit_mode(commands.len());
    if matches!(mode, AuditMode::Single) {
        let command = commands.next().expect("one audit command");
        return Ok(vec![
            match read_certified(store, source, command, session).await {
                Ok(evidence) => Ok(evidence),
                Err(error) => Err(command_failure(mode, error)?),
            },
        ]);
    }
    let mut plans = Vec::with_capacity(commands.len());
    for command in commands {
        let prepared = match plan(store, source, command, session).await {
            Ok(prepared) => Ok(prepared),
            Err(error) => Err(command_failure(mode, error)?),
        };
        plans.push((command, prepared));
    }

    let mut tail = points::AuditTail::new(
        plans
            .iter()
            .filter_map(|(_, prepared)| prepared.as_ref().ok())
            .flat_map(EvidencePlan::requested)
            .flatten()
            .filter(|seq| *seq >= source.head.active_start_seq as u64),
    );
    let mut results = Vec::with_capacity(plans.len());
    for (command, prepared) in plans {
        let result = match prepared {
            Ok(prepared) => {
                let points = prepared.requested();
                match points::read_with_tail(store, &source.head, points, &mut tail, session).await
                {
                    Ok(rows) => prepared.certify(source, command, &rows),
                    Err(error) => Err(ReadError::Read(error)),
                }
            }
            Err(error) => Err(ReadError::Read(error)),
        };
        results.push(match result {
            Ok(evidence) => Ok(evidence),
            Err(error) => Err(command_failure(mode, error)?),
        });
    }
    Ok(results)
}

/// The error of this command, or the failure that ends the audit.
// formal: core — Keep a failure with its own command, except a driver failure of a shared audit. | Rust error types | Report absent or contradicting evidence as corrupt. | agent_log_segments::command_evidence::rules::audit_outcome
fn command_failure(
    mode: AuditMode,
    error: ReadError,
) -> std::result::Result<TransactionLogError, TransactionLogError> {
    let (failure, error) = match error {
        ReadError::Read(error @ TransactionLogError::Driver(_)) => {
            (EvidenceFailure::Driver, Some(error))
        }
        ReadError::Read(error) => (EvidenceFailure::Domain, Some(error)),
        ReadError::Missing => (EvidenceFailure::Missing, None),
        ReadError::Contradiction => (EvidenceFailure::Contradiction, None),
    };
    match (audit_outcome(mode, failure), error) {
        (AuditOutcome::Stop, Some(error)) => Err(error),
        (AuditOutcome::Report, Some(error)) => Ok(error),
        _ => Ok(corrupt().into()),
    }
}
