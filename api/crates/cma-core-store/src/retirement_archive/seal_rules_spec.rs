verus! {

pub open spec fn archive_original_id_matches<E>(id: &Result<&str, E>, expected: &str) -> bool {
    id matches Ok(id) && id@ == expected@
}

#[verifier::prophetic]
pub open spec fn archive_original_owner_answer<'a, B, E, F: FnOnce(Option<&'a B>, Option<&'a B>) -> bool>(
    id: &Result<&str, E>, expected_id: &str, owner: (Option<&'a B>, Option<&'a B>), equal: F,
) -> bool {
    archive_original_id_matches(id, expected_id) ==>
        crate::rules::answers_one_result_for(equal, owner.0, owner.1)
}

#[verifier::prophetic]
pub open spec fn archive_original_route_result<'a, T, B, E, F: FnOnce(Option<&'a B>, Option<&'a B>) -> bool>(
    id: &Result<&str, E>, expected_id: &str, owner: (Option<&'a B>, Option<&'a B>),
    lease: &ArchiveLeaseField<T>, equal: F, route: &OriginalArchiveLease<T>,
) -> bool {
    if !archive_original_id_matches(id, expected_id) {
        *route == OriginalArchiveLease::Refused
    } else {
        match route {
            OriginalArchiveLease::Historical => (lease is Missing || lease is Null) && equal.ensures(owner, true),
            OriginalArchiveLease::Numbered(original) => *lease == ArchiveLeaseField::Stored(*original) && equal.ensures(owner, true),
            OriginalArchiveLease::Refused => equal.ensures(owner, false),
        }
    }
}

pub open spec fn archive_evidence_text_result<E>(actual: &Result<&str, E>, expected: &str, matches: bool) -> bool {
    matches <==> archive_original_id_matches(actual, expected)
}

pub open spec fn historical_archive_seal_result(observed: &HistoricalArchiveSeal<'_>, valid: bool) -> bool {
    valid <==> match observed {
        HistoricalArchiveSeal::Parent { status, revision, expected } => status is Retiring && revision == expected,
        HistoricalArchiveSeal::Intent { digest, expected_digest, sandbox, expected_sandbox, transition } =>
            digest@ == expected_digest@ && sandbox@ == expected_sandbox@
            && (transition matches Some(status) && status is Retiring),
    }
}

pub open spec fn archive_original_fence_result<E>(
    kind: MajorOpKind, phase: OpExecPhase, current: u64, slot: &Result<bool, E>,
    out: Option<u64>,
) -> bool {
    match out {
        Some(fence) => fence == current && current > 0
            && kind is RetireSandbox && phase is Executing && *slot == Ok(true),
        None => !(kind is RetireSandbox && phase is Executing && current > 0 && *slot == Ok(true)),
    }
}

pub open spec fn archive_numbered_seal_result<E>(observed: &NumberedArchiveSeal<'_, E>, valid: bool) -> bool {
    valid <==> match observed {
        NumberedArchiveSeal::Lease { original, admitted_id, current_id } => original.is_ok() && admitted_id@ == current_id@,
        NumberedArchiveSeal::Fences { admitted, current } => admitted == current,
    }
}

}
