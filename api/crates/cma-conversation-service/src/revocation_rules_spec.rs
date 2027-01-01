verus! {

pub open spec fn revocation_page_rule(limit: u32, count: usize, require_rows: bool, result: bool) -> bool {
    result <==> count as nat <= limit as nat && (require_rows ==> count > 0)
}

pub open spec fn revocation_discovery_entry_rule(
    phase: RevocationPhase, previous: Option<&[u8]>, current: &[u8], result: bool,
) -> bool {
    result <==> phase is Pending && match previous {
        Some(previous) => cma_types::content_digest::order::lex_less(
            previous@, current@,
        ),
        None => true,
    }
}

pub open spec fn revocation_discovery_cursor_rule<Key>(
    limit: u32, count: usize, last: Option<Key>, result: Option<Key>,
) -> bool {
    (count as nat == limit as nat ==> result == last)
        && (count as nat != limit as nat ==> result is None)
}

pub open spec fn revocation_capture_rule(
    expected: &str, observed: &str, phase: RevocationPhase, result: RevocationCapture,
) -> bool {
    match result {
        RevocationCapture::WrongOperation => expected@ != observed@,
        RevocationCapture::AlreadyEffective => expected@ == observed@ && phase is Effective,
        RevocationCapture::ReadMembers => expected@ == observed@ && phase is Pending,
    }
}

pub open spec fn revocation_member_rule(
    after: u32, ordinal: u32, frozen: u32, epoch: u64, observed_epoch: u64, result: bool,
) -> bool {
    result <==> ordinal as nat == after as nat + 1 && ordinal <= frozen && observed_epoch == epoch
}

pub open spec fn revocation_identity_rule<const TEXT: usize, const NUMBERS: usize>(
    left: &RetainedIdentity<'_, TEXT, NUMBERS>, right: &RetainedIdentity<'_, TEXT, NUMBERS>,
    result: bool,
) -> bool {
    result <==> (forall |i: int| 0 <= i < NUMBERS ==> #[trigger] left.numbers@[i] == right.numbers@[i])
        && (forall |i: int| 0 <= i < TEXT ==> (#[trigger] left.text@[i])@ == right.text@[i]@)
}

pub open spec fn revocation_finalized_rule<const TEXT: usize, const NUMBERS: usize>(
    original: &RetainedIdentity<'_, TEXT, NUMBERS>, observed: &RetainedIdentity<'_, TEXT, NUMBERS>,
    phase: RevocationPhase, result: bool,
) -> bool {
    result <==> phase is Effective && revocation_identity_rule(original, observed, true)
}

pub open spec fn retained_barrier_rule<const TEXT: usize, const NUMBERS: usize>(
    previous: Option<&RetainedIdentity<'_, TEXT, NUMBERS>>, observed: &RetainedIdentity<'_, TEXT, NUMBERS>,
    result: bool,
) -> bool {
    result <==> (previous matches Some(barrier) && revocation_identity_rule(barrier, observed, true))
}


pub open spec fn member_evidence_rule<Barrier>(
    completed: bool, barrier: Option<Barrier>, result: MemberEvidence<Barrier>,
) -> bool {
    match result {
        MemberEvidence::QueryParticipant => !completed,
        MemberEvidence::ValidateRetained(original) => completed && barrier == Some(original),
        MemberEvidence::MissingBarrier => completed && barrier is None,
    }
}

pub open spec fn revocation_finish_rule<E>(expected: usize, outcomes: Seq<Result<(), E>>, result: bool) -> bool {
    let all_members = outcomes.len() == expected;
    result <==> all_members && (forall |i: int| 0 <= i < outcomes.len() ==> (#[trigger] outcomes[i]) is Ok)
}

}
