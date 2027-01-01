verus! {

pub open spec fn cleanup_covered_rule(admitted: bool, quarantined: bool, covered: bool) -> bool {
    covered == (admitted || quarantined)
}

pub open spec fn guard_arming_rule(requested: bool, covered: bool, armed: bool) -> bool {
    armed == (requested && !covered)
}

pub open spec fn guard_release_rule(
    admission: bool, armed_session: Option<bool>, release: SessionRelease,
) -> bool {
    &&& (release is HandToAdmission) == admission
    &&& (release is EndServerSession) == (!admission && armed_session == Some(true))
}

pub open spec fn admission_cleanup_rule<S, P>(
    session: Option<S>, permits: Option<P>, owned: Option<(S, P)>,
) -> bool {
    match owned {
        Some((held, kept)) => session == Some(held) && permits == Some(kept),
        None => session is None || permits is None,
    }
}

pub open spec fn quarantine_cleanup_rule<S, E, C>(
    session: Option<S>, epoch: Option<E>, slot: Option<C>, owned: Option<(S, E, C)>,
) -> bool {
    match owned {
        Some((held, client, place)) =>
            session == Some(held) && epoch == Some(client) && slot == Some(place),
        None => session is None || epoch is None || slot is None,
    }
}

pub open spec fn admitted_permit_rule(
    same_session: bool, permit: Option<u64>, found: Option<u64>,
) -> bool {
    found == if same_session { permit } else { None }
}

pub open spec fn member_admission_rule(
    same_session: bool, members: usize, named: bool, evidence: MemberAdmission,
) -> bool {
    &&& evidence.same_session == same_session
    &&& evidence.any_member == (members > 0)
    &&& evidence.this_member == named
}

pub open spec fn member_admitted_rule(evidence: &MemberAdmission, admitted: bool) -> bool {
    admitted == (evidence.same_session && evidence.this_member)
}

pub open spec fn member_mismatched_rule(evidence: &MemberAdmission, mismatched: bool) -> bool {
    mismatched == (evidence.same_session && evidence.any_member && !evidence.this_member)
}

pub open spec fn kill_custody_rule(reply: &KillReply, custody: KillCustody) -> bool {
    (custody is ReturnSession) == (reply is Acknowledged)
}

pub open spec fn command_outcome_rule(
    failed: bool, code: Option<i32>, outcome: CommandOutcome,
) -> bool {
    &&& (outcome is Succeeded) == !failed
    &&& (outcome is WriteConflict) == (failed && code == Some(112i32))
}

pub open spec fn quarantine_capacity_rule(
    capacity: usize, deadline_nanos: u128, accepted: Option<(usize, u64)>,
) -> bool {
    match accepted {
        Some((slots, nanos)) => slots == capacity && nanos as u128 == deadline_nanos
            && 1 <= slots && slots <= 64 && 1 <= nanos && nanos <= 10_000_000_000,
        None => capacity == 0 || capacity > 64 || deadline_nanos == 0 || deadline_nanos > 10_000_000_000,
    }
}

pub open spec fn cleanup_permits_rule<P>(end: QuarantineEnd, permits: Vec<P>, split: CleanupPermits<P>) -> bool {
    match end {
        QuarantineEnd::Requested => split.released@ == permits@ && split.carried@.len() == 0,
        QuarantineEnd::Dropped => split.carried@ == permits@ && split.released@.len() == 0,
    }
}

}
