use cma_ops::segment_operator_authority_rules::SegmentAccess;
use cma_ops::segment_operator_execution_rules::*;
use cma_ops::segment_operator_parse_rules::SegmentOperation;

#[test]
fn operator_preflight_keeps_role_targets_and_connection_budget() {
    let role = segment_operator_preflight::<u64>(SegmentOperation::Role(SegmentAccess::GateRead));
    assert!(matches!(
        role,
        OperatorPreflight::PrintRole(SegmentAccess::GateRead)
    ));

    let gate = segment_operator_preflight(SegmentOperation::Gate(19));
    assert!(matches!(
        gate,
        OperatorPreflight::Connect {
            selection_seconds: 5,
            connect_seconds: 5,
            effect: OperatorEffect::Segments(OperatorSegmentEffect::Gate(19)),
        }
    ));

    let agent = "agent-original".to_owned();
    let legacy = segment_operator_preflight::<u64>(SegmentOperation::LegacyAnswer {
        agent: agent.clone(),
        sequence: 2,
    });
    assert!(matches!(
        legacy,
        OperatorPreflight::Connect {
            effect: OperatorEffect::LegacyAnswer {
                agent: kept, sequence: 2, label: "legacy_answer_prepare",
            },
            ..
        } if kept == agent
    ));

    let proof = segment_operator_preflight::<u64>(SegmentOperation::ActiveProof(agent.clone()));
    assert!(matches!(
        proof,
        OperatorPreflight::Connect {
            effect: OperatorEffect::Segments(OperatorSegmentEffect::ActiveProof {
                agent: kept, label: "active_proof_prepare",
            }),
            ..
        } if kept == agent
    ));

    let audit = segment_operator_preflight::<u64>(SegmentOperation::Audit {
        action: OperatorAuditAction::Cancel,
        agent: agent.clone(),
        id: "audit-original".to_owned(),
    });
    assert!(matches!(
        audit,
        OperatorPreflight::Connect {
            effect: OperatorEffect::Segments(OperatorSegmentEffect::Audit {
                effect: OperatorAuditEffect::RunUnit { cancel: true, label: "audit_cancel" },
                agent: kept,
                id,
            }),
            ..
        } if kept == agent && id == "audit-original"
    ));
}

#[test]
fn audit_effect_keeps_action_and_label() {
    assert!(matches!(
        segment_operator_audit_effect(OperatorAuditAction::RunUnit),
        OperatorAuditEffect::RunUnit {
            cancel: false,
            label: "audit_unit"
        },
    ));
    assert!(matches!(
        segment_operator_audit_effect(OperatorAuditAction::Cancel),
        OperatorAuditEffect::RunUnit {
            cancel: true,
            label: "audit_cancel"
        },
    ));
    assert!(matches!(
        segment_operator_audit_effect(OperatorAuditAction::Install),
        OperatorAuditEffect::Install {
            label: "audit_install"
        },
    ));
}

#[test]
fn every_operator_schema_requires_zero_pending() {
    for (schema, expected) in [
        (
            OperatorSchema::Segments,
            "operator requires the completed additive schema migration",
        ),
        (
            OperatorSchema::ActiveProof,
            "active log proof preparation requires its completed schema migration",
        ),
        (
            OperatorSchema::LegacyAnswer,
            "legacy answer preparation requires its completed schema migration",
        ),
    ] {
        assert_eq!(segment_operator_schema_ready(schema, 0), Ok(()));
        assert_eq!(segment_operator_schema_ready(schema, 1), Err(expected));
        assert_eq!(
            segment_operator_schema_ready(schema, usize::MAX),
            Err(expected)
        );
    }
}

#[test]
fn operator_deadline_and_refusals_keep_retry_guidance() {
    let deadline = segment_operator_deadline();
    assert_eq!(deadline.seconds, 45);
    assert_eq!(
        deadline.refusal,
        "operator deadline; inspect the same audit ID or gate revision before retry"
    );
    for (failure, expected) in [
        (
            OperatorLegacyFailure::Missing,
            "no eligible completed legacy answer",
        ),
        (
            OperatorLegacyFailure::Corrupt,
            "legacy answer source could not be verified",
        ),
        (
            OperatorLegacyFailure::SequenceConflict,
            "legacy answer source could not be verified",
        ),
        (
            OperatorLegacyFailure::Other,
            "legacy answer preparation refused or commit uncertain",
        ),
    ] {
        assert_eq!(segment_operator_legacy_failure(failure), expected);
    }
}
