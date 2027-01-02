verus! {

use crate::writer::{expiry_result, lexically_before, revision_result};
use cma_sandbox_domain::lease::{lease_facts, lease_renew_rule};
use vstd::utf8::encode_utf8;

pub open spec fn memory_write_result<T, A, W, D>(
    effect: WorkspaceEffect<T, A, W, D>,
    request: MemoryWriteRequest<'_>,
    result: Result<MemoryWrite<WorkspaceEffect<T, A, W, D>>, MemoryWriteError>,
) -> bool {
    let expiry = if lexically_before(encode_utf8(request.numbered_expiry@), encode_utf8(request.requested_expiry@)) {
        request.numbered_expiry@
    } else {
        request.requested_expiry@
    };
    let valid = cma_runtime_wire::nonblank_text_rule(request.holder@, true) && lexically_before(encode_utf8(request.now@), encode_utf8(expiry));
    &&& (result == Err(MemoryWriteError::InvalidLease) <==> !valid)
    &&& (result == Err(MemoryWriteError::FenceExhausted) <==> valid && request.work_fence == u64::MAX)
    &&& (result == Err(MemoryWriteError::RevisionExhausted) <==> valid
        && request.work_fence < u64::MAX && request.previous_revision == u64::MAX)
    &&& match result {
        Ok(plan) => plan.holder == request.holder && plan.expiry@ == expiry
            && plan.fence == request.work_fence
            && plan.next_fence as int == request.work_fence as int + 1
            && revision_result(request.previous_revision, Some(plan.revision))
            && plan.effect == effect,
        Err(_) => true,
    }
}

pub open spec fn renewal_result(
    previous: OrdinaryCustody<'_>, actual: OrdinaryCustody<'_>, result: bool,
) -> bool {
    result == (previous.holder@ == actual.holder@ && previous.fence == actual.fence
        && !lexically_before(encode_utf8(actual.expiry@), encode_utf8(previous.expiry@)))
}

pub open spec fn publication_records_result<T, U>(
    effect: Option<T>, workspace: Option<U>, result: Result<(T, U), PublicationLookupError>,
) -> bool {
    match (effect, workspace) {
        (None, _) => result == Err(PublicationLookupError::MissingEffect),
        (Some(_), None) => result == Err(PublicationLookupError::MissingWorkspace),
        (Some(effect), Some(workspace)) => result == Ok((effect, workspace)),
    }
}

pub open spec fn memory_workspace_renewal_result(
    kind: Option<MajorOpKind>, incumbent: Option<&ActiveOpLease>, holder: &str,
    now_ms: i64, result: MemoryWorkspaceRenewal,
) -> bool {
    let matched = (kind, incumbent) matches (Some(kind), Some(lease))
        && { let stored = lease_facts(lease); stored.1 as u8 == kind as u8 && stored.4 == holder@ };
    match result {
        MemoryWorkspaceRenewal::Legacy => kind is None && incumbent is None,
        MemoryWorkspaceRenewal::Numbered(renewed) => incumbent matches Some(held)
            && matched && lease_renew_rule(held, now_ms, Some(renewed)),
        MemoryWorkspaceRenewal::Decline => (kind is Some || incumbent is Some)
            && (!matched || (incumbent matches Some(held) && lease_renew_rule(held, now_ms, None))),
    }
}

pub open spec fn memory_workspace_renewal_expiry_result(
    current: String, requested: String, numbered: Option<String>, result: String,
) -> bool {
    let ordinary = if lexically_before(encode_utf8(requested@), encode_utf8(current@)) {
        current
    } else {
        requested
    };
    match numbered {
        None => result@ == ordinary@,
        Some(bound) => expiry_result(ordinary, bound, result),
    }
}

}
