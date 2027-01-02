verus! {

pub open spec fn terminal_plan_rule<R>(
    held: OpExecPhase, rollback: Option<R>, plan: Option<TerminalPlan<R>>,
) -> bool {
    match rollback {
        None => {
            &&& plan is Some <==> held is Executing
            &&& plan matches Some(plan) ==> plan.phase == held && plan.guard is BeforeDeadline
        },
        Some(recorded) => {
            &&& plan is Some <==> held is FencingRollback
            &&& plan matches Some(plan) ==> plan.phase == held && plan.guard == TerminalGuard::Recorded(recorded)
        },
    }
}

pub open spec fn returns_to_active_unretained(
    kind: MajorOpKind, status: Option<&str>, evidence: &QuiescenceEvidence,
) -> bool {
    &&& kind is PauseSandbox
    &&& status matches Some(status) && status@ == "active"@
    &&& !(*evidence is RetainedRuntime)
}

#[verifier::prophetic]
pub open spec fn rollback_admission_rule<F: FnOnce() -> bool>(
    proved: F, kind: MajorOpKind, status: Option<&str>, evidence: &QuiescenceEvidence,
    admitted: Result<(), RollbackRefusal>,
) -> bool {
    let matches = exists |holds: bool| #[trigger] proved.ensures((), holds) && holds;
    let differs = exists |holds: bool| #[trigger] proved.ensures((), holds) && !holds;
    match admitted {
        Err(RollbackRefusal::ForeignProof) => differs,
        Err(RollbackRefusal::RuntimeNotRetained) => matches && returns_to_active_unretained(kind, status, evidence),
        Ok(()) => matches && !returns_to_active_unretained(kind, status, evidence),
    }
}

pub open spec fn terminal_status_rule(next: Option<&str>, in_flight: &str, status: Option<&str>) -> bool {
    match status {
        Some(status) => next matches Some(named) && status@ == named@ && named@ != in_flight@,
        None => next matches Some(named) ==> named@ == in_flight@,
    }
}

pub open spec fn status_copy_rule<R>(record: Option<R>, copy: StatusCopy<R>) -> bool {
    match record {
        Some(record) => copy == StatusCopy::Inside(record),
        None => copy is Path,
    }
}

pub open spec fn update_operator(name: &str) -> bool {
    name@ == "$set"@ || name@ == "$unset"@ || name@ == "$inc"@ || name@ == "$addToSet"@ || name@ == "$pull"@
}

pub open spec fn supported_operator_rule(name: &str, supported: bool) -> bool {
    supported == update_operator(name)
}

pub open spec fn operation_field(root: &str) -> bool {
    ||| root@ == "_id"@
    ||| root@ == "op_lease"@
    ||| root@ == "op_terminal_result"@
    ||| root@ == "op_committed_phase"@
    ||| root@ == "op_rollback_proof"@
    ||| root@ == "op_rollback_cause"@
}

pub open spec fn some_operation_field(roots: Seq<&str>) -> bool {
    exists|i: int| 0 <= i < roots.len() && operation_field(#[trigger] roots[i])
}

pub open spec fn authority_field_rule(root: &str, owned: bool) -> bool {
    owned == operation_field(root)
}

pub open spec fn terminal_operator_rule(
    operator: &TerminalOperator<'_>, refusal: Option<TerminalUpdateRefusal>,
) -> bool {
    match operator.roots {
        None => refusal == Some(TerminalUpdateRefusal::Shape),
        Some(roots) => if !update_operator(operator.name) {
            refusal == Some(TerminalUpdateRefusal::Operator)
        } else if some_operation_field(roots@) {
            refusal == Some(TerminalUpdateRefusal::Authority)
        } else {
            refusal is None
        },
    }
}

pub open spec fn terminal_update_rule(
    operators: Seq<TerminalOperator<'_>>, refusal: Option<TerminalUpdateRefusal>,
) -> bool {
    match refusal {
        None => forall|i: int| 0 <= i < operators.len() ==> terminal_operator_rule(&#[trigger] operators[i], None),
        Some(_) => exists|i: int| {
            &&& 0 <= i < operators.len()
            &&& terminal_operator_rule(&#[trigger] operators[i], refusal)
            &&& forall|j: int| 0 <= j < i ==> terminal_operator_rule(&#[trigger] operators[j], None)
        },
    }
}

pub open spec fn terminal_field_root_rule(field: Seq<u8>, end: int) -> bool {
    &&& 0 <= end <= field.len()
    &&& (end < field.len() ==> field[end] == b'.')
    &&& forall |i: int| 0 <= i < end ==> #[trigger] field[i] != b'.'
}


pub open spec fn terminal_field_projection_rule<T>(raw: Option<Option<T>>, result: Option<T>) -> bool {
    match result {
        Some(value) => raw == Some(Some(value)),
        None => raw is None || (raw matches Some(inner) && inner is None),
    }
}

}
