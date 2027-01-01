//! Admission, effect selection and refusal rules for the Agent log operator.

use crate::segment_operator_authority_rules::SegmentAccess;
use crate::segment_operator_parse_rules::SegmentOperation;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("segment_operator_execution_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperatorAuditAction {
    RunUnit,
    Cancel,
    Install,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OperatorAuditEffect {
    RunUnit { cancel: bool, label: &'static str },
    Install { label: &'static str },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OperatorSegmentEffect<Gate> {
    Gate(Gate),
    ActiveProof {
        agent: String,
        label: &'static str,
    },
    Audit {
        effect: OperatorAuditEffect,
        agent: String,
        id: String,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OperatorEffect<Gate> {
    LegacyAnswer {
        agent: String,
        sequence: u64,
        label: &'static str,
    },
    Segments(OperatorSegmentEffect<Gate>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OperatorPreflight<Gate> {
    PrintRole(SegmentAccess),
    Connect {
        selection_seconds: u64,
        connect_seconds: u64,
        effect: OperatorEffect<Gate>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum OperatorSchema {
    Segments,
    ActiveProof,
    LegacyAnswer,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OperatorLegacyFailure {
    Missing,
    Corrupt,
    SequenceConflict,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OperatorDeadline {
    pub seconds: u64,
    pub refusal: &'static str,
}

/// Keep the original deadline and same-identity retry guidance.
#[cfg_attr(verus_keep_ghost, verus_spec(deadline => ensures segment_operator_deadline_rule(deadline)))]
pub fn segment_operator_deadline() -> OperatorDeadline {
    OperatorDeadline {
        seconds: 45,
        refusal: "operator deadline; inspect the same audit ID or gate revision before retry",
    }
}

/// Keep each audit effect and its published operation label together.
#[cfg_attr(verus_keep_ghost, verus_spec(effect => ensures segment_operator_audit_effect_rule(action, effect)))]
pub fn segment_operator_audit_effect(action: OperatorAuditAction) -> OperatorAuditEffect {
    match action {
        OperatorAuditAction::RunUnit => OperatorAuditEffect::RunUnit {
            cancel: false,
            label: "audit_unit",
        },
        OperatorAuditAction::Cancel => OperatorAuditEffect::RunUnit {
            cancel: true,
            label: "audit_cancel",
        },
        OperatorAuditAction::Install => OperatorAuditEffect::Install {
            label: "audit_install",
        },
    }
}

/// Role printing stops before connecting; other commands carry their original targets.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures segment_operator_preflight_rule(operation, plan)))]
pub fn segment_operator_preflight<Gate>(
    operation: SegmentOperation<Gate, OperatorAuditAction>,
) -> OperatorPreflight<Gate> {
    let effect = match operation {
        SegmentOperation::Role(access) => return OperatorPreflight::PrintRole(access),
        SegmentOperation::Gate(command) => {
            OperatorEffect::Segments(OperatorSegmentEffect::Gate(command))
        }
        SegmentOperation::ActiveProof(agent) => {
            OperatorEffect::Segments(OperatorSegmentEffect::ActiveProof {
                agent,
                label: "active_proof_prepare",
            })
        }
        SegmentOperation::Audit { action, agent, id } => {
            OperatorEffect::Segments(OperatorSegmentEffect::Audit {
                effect: segment_operator_audit_effect(action),
                agent,
                id,
            })
        }
        SegmentOperation::LegacyAnswer { agent, sequence } => OperatorEffect::LegacyAnswer {
            agent,
            sequence,
            label: "legacy_answer_prepare",
        },
    };
    OperatorPreflight::Connect {
        selection_seconds: 5,
        connect_seconds: 5,
        effect,
    }
}

/// The designated migration must have no pending work before the operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures segment_operator_schema_ready_rule(schema, pending, result)))]
pub fn segment_operator_schema_ready(
    schema: OperatorSchema,
    pending: usize,
) -> Result<(), &'static str> {
    if pending == 0 {
        return Ok(());
    }
    Err(match schema {
        OperatorSchema::Segments => "operator requires the completed additive schema migration",
        OperatorSchema::ActiveProof => {
            "active log proof preparation requires its completed schema migration"
        }
        OperatorSchema::LegacyAnswer => {
            "legacy answer preparation requires its completed schema migration"
        }
    })
}

/// Only the original not-found and source-rejection tags have a specific answer.
#[cfg_attr(verus_keep_ghost, verus_spec(message => ensures segment_operator_legacy_failure_rule(failure, message)))]
pub fn segment_operator_legacy_failure(failure: OperatorLegacyFailure) -> &'static str {
    match failure {
        OperatorLegacyFailure::Missing => "no eligible completed legacy answer",
        OperatorLegacyFailure::Corrupt | OperatorLegacyFailure::SequenceConflict => {
            "legacy answer source could not be verified"
        }
        OperatorLegacyFailure::Other => "legacy answer preparation refused or commit uncertain",
    }
}
