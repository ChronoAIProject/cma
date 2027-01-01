verus! {

pub open spec fn segment_operator_deadline_rule(deadline: OperatorDeadline) -> bool {
    deadline.seconds == 45
        && deadline.refusal@ == "operator deadline; inspect the same audit ID or gate revision before retry"@
}

pub open spec fn segment_operator_audit_effect_rule(
    action: OperatorAuditAction,
    effect: OperatorAuditEffect,
) -> bool {
    match effect {
        OperatorAuditEffect::RunUnit { cancel, label } => {
            if cancel {
                action is Cancel && label@ == "audit_cancel"@
            } else {
                action is RunUnit && label@ == "audit_unit"@
            }
        }
        OperatorAuditEffect::Install { label } => action is Install && label@ == "audit_install"@,
    }
}

pub open spec fn segment_operator_preflight_rule<Gate>(
    operation: SegmentOperation<Gate, OperatorAuditAction>,
    plan: OperatorPreflight<Gate>,
) -> bool {
    match plan {
        OperatorPreflight::PrintRole(access) => {
            operation matches SegmentOperation::Role(requested) && access == requested
        }
        OperatorPreflight::Connect { selection_seconds, connect_seconds, effect } => {
            selection_seconds == 5 && connect_seconds == 5 && match effect {
                OperatorEffect::LegacyAnswer { agent, sequence, label } => {
                    operation matches SegmentOperation::LegacyAnswer {
                        agent: requested, sequence: requested_sequence
                    } && agent == requested && sequence == requested_sequence
                        && label@ == "legacy_answer_prepare"@
                }
                OperatorEffect::Segments(OperatorSegmentEffect::Gate(command)) => {
                    operation matches SegmentOperation::Gate(requested) && command == requested
                }
                OperatorEffect::Segments(OperatorSegmentEffect::ActiveProof { agent, label }) => {
                    operation matches SegmentOperation::ActiveProof(requested) && agent == requested
                        && label@ == "active_proof_prepare"@
                }
                OperatorEffect::Segments(OperatorSegmentEffect::Audit { effect, agent, id }) => {
                    operation matches SegmentOperation::Audit {
                        action, agent: requested, id: requested_id
                    } && agent == requested && id == requested_id
                        && segment_operator_audit_effect_rule(action, effect)
                }
            }
        }
    }
}

pub open spec fn segment_operator_schema_ready_rule(
    schema: OperatorSchema,
    pending: usize,
    result: Result<(), &'static str>,
) -> bool {
    match result {
        Ok(()) => pending == 0,
        Err(message) => pending > 0 && match schema {
            OperatorSchema::Segments => message@ == "operator requires the completed additive schema migration"@,
            OperatorSchema::ActiveProof => message@ == "active log proof preparation requires its completed schema migration"@,
            OperatorSchema::LegacyAnswer => message@ == "legacy answer preparation requires its completed schema migration"@,
        },
    }
}

pub open spec fn segment_operator_legacy_failure_rule(
    failure: OperatorLegacyFailure,
    message: &str,
) -> bool {
    (message@ == "no eligible completed legacy answer"@ && failure is Missing)
        || (message@ == "legacy answer source could not be verified"@
            && (failure is Corrupt || failure is SequenceConflict))
        || (message@ == "legacy answer preparation refused or commit uncertain"@ && failure is Other)
}
}
