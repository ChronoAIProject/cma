verus! {

pub open spec fn terminal_drop_rule<S>(spare: Option<S>, next: TerminalDrop<S>) -> bool {
    match next {
        TerminalDrop::Keep => spare is None,
        TerminalDrop::Replace(replacement) => spare == Some(replacement),
    }
}

pub open spec fn scoped_quarantine_rule<E>(matched: Result<bool, E>, covered: bool) -> bool {
    covered == (matched matches Ok(same) && same)
}

pub open spec fn quarantine_admission_rule<A, P>(
    admission: Option<(A, Vec<P>)>, parts: (Option<A>, Vec<P>),
) -> bool {
    match admission {
        Some((scope, permits)) => parts.0 == Some(scope) && parts.1@ == permits@,
        None => parts.0 is None && parts.1@.len() == 0,
    }
}

pub open spec fn ambiguous_session_rule<S>(
    session: Option<S>, next: AmbiguousSession<S>,
) -> bool {
    match next {
        AmbiguousSession::StashBeforeRetiring(stashed) => session == Some(stashed),
        AmbiguousSession::Retire => session is None,
    }
}

pub open spec fn quarantine_drop_rule(armed: bool, next: QuarantineDrop) -> bool {
    (next is CarryPermits) == armed
}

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


#[verifier::prophetic]
pub open spec fn quarantine_session_pair_rule<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    retained: &'a T, requested: &'a T, compare: F, matches: bool,
) -> bool {
    compare.ensures((retained, requested), matches)
}

pub open spec fn quarantine_runtime_rule<T, R, E>(
    observed: Option<(T, Result<R, E>)>, action: QuarantineRuntime<T, R, E>,
) -> bool {
    match observed {
        None => action is NoCustody,
        Some((held, Ok(runtime))) => action matches QuarantineRuntime::Kill(original, selected)
            && original == held && selected == runtime,
        Some((held, Err(error))) => action matches QuarantineRuntime::RetireWithoutKill(original, failure)
            && original == held && failure == error,
    }
}

}
