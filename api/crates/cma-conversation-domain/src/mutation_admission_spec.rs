verus! {

pub open spec fn mutation_proofs_rule(proofs: MutationProofs, admission: bool, valid: bool) -> bool {
    let count = (if proofs.settings { 1int } else { 0 }) + (if proofs.execution { 1int } else { 0 })
        + (if proofs.trigger { 1int } else { 0 });
    valid <==> count == 0 || (count == 1 && admission && proofs.guard && (proofs.settings <==> !proofs.claim))
}

pub open spec fn input_admission_rule(
    logged: bool, queued: bool, before: InputMarks, after: InputMarks, admits: bool,
) -> bool {
    let same_operation = after.operation is None || after.operation == before.operation;
    let same_attempt = after.attempt is None || after.attempt == before.attempt;
    !admits <==> !logged && !queued && same_operation && same_attempt
}

pub open spec fn ended_interrupt_rule(
    unconfirmed: bool, ready: bool, stopping: bool, active: Option<u64>, generation: Option<u64>, issued: u64,
    retires: bool,
) -> bool {
    retires <==> unconfirmed && ready && !stopping && active is None && generation is Some
        && generation->Some_0 == issued
}

pub open spec fn parent_admission_rule(
    input: bool, recovery: bool, claimed: bool, parent: AdmittingParent, admitted: Result<(), ParentRefusal>,
) -> bool {
    let own = parent.same_parent && (input || recovery);
    let ready = parent.unchanged && (parent.active || parent.transitional)
        && (claimed || recovery ==> parent.active);
    match admitted {
        Ok(_) => own && !parent.capturing && ready,
        Err(ParentRefusal::CheckpointInProgress) => own && parent.capturing,
        Err(ParentRefusal::Conflict) => !own || (!parent.capturing && !ready),
    }
}

}
