//! Dispatch Agent log arguments to their existing owner parsers.

use crate::segment_operator_authority_rules::SegmentAccess;
use crate::segment_operator_parse_rules::{
    segment_operator_access, segment_operator_legacy_sequence, segment_operator_shape,
    SegmentOperation, SegmentOperationInput,
};

/// The audit parser supplies the original typed action and identities.
pub struct SegmentAuditCommand<Audit> {
    pub action: Audit,
    pub agent: String,
    pub id: String,
}

/// Report the typed Gate action observed in the application's parser.
pub trait SegmentGateStatus {
    fn is_status(&self) -> bool;
}

impl<Gate: SegmentGateStatus, Audit> SegmentOperation<Gate, Audit> {
    // formal: core — Forward the parsed operation and its original Gate action observation. | segment_operator_parse_rules::segment_operator_access
    pub fn access(&self) -> SegmentAccess {
        segment_operator_access(self, Gate::is_status)
    }
}

// formal: core — Use the selected owner parser or keep the exact original argument spans through the signed decimal parser. | segment_operator_parse_rules::segment_operator_shape
pub fn operation<Gate, Audit>(
    arguments: &[String],
    gate: impl FnOnce(&[String]) -> Result<Gate, &'static str>,
    audit: impl FnOnce(&[String]) -> Result<SegmentAuditCommand<Audit>, &'static str>,
) -> Result<SegmentOperation<Gate, Audit>, &'static str> {
    match segment_operator_shape(arguments)? {
        SegmentOperationInput::Gate => gate(arguments).map(SegmentOperation::Gate),
        SegmentOperationInput::Audit => {
            let command = audit(arguments)?;
            Ok(SegmentOperation::Audit {
                action: command.action,
                agent: command.agent,
                id: command.id,
            })
        }
        SegmentOperationInput::Role(access) => Ok(SegmentOperation::Role(access)),
        SegmentOperationInput::ActiveProof(agent) => {
            Ok(SegmentOperation::ActiveProof(agent.into()))
        }
        SegmentOperationInput::LegacyAnswer { agent, sequence } => {
            let sequence = segment_operator_legacy_sequence(sequence.parse::<i64>().ok())?;
            Ok(SegmentOperation::LegacyAnswer {
                agent: agent.into(),
                sequence,
            })
        }
    }
}
