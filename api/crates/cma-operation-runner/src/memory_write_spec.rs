verus! {

use crate::writer::{lexically_before, revision_result};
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

#[verifier::prophetic]
pub open spec fn compared_expiry_result<F: Fn(&str) -> bool>(
    stored: Option<OrdinaryCustody<'_>>, expected: Option<OrdinaryCustody<'_>>, readable: F,
    compared: ComparedExpiry,
) -> bool {
    let read = (stored is Some ==> readable.ensures((stored->0.expiry,), true))
        && (expected is Some ==> readable.ensures((expected->0.expiry,), true));
    let renewed = stored is Some && expected is Some && renewal_result(expected->0, stored->0, true);
    match compared {
        ComparedExpiry::Unreadable => (stored is Some && readable.ensures((stored->0.expiry,), false))
            || (expected is Some && readable.ensures((expected->0.expiry,), false)),
        ComparedExpiry::Stored => read && renewed,
        ComparedExpiry::Expected => read && !renewed,
    }
}

pub open spec fn compared_custody_result<S, T>(
    stored: Option<S>, expected: Option<T>, compared: Option<T>,
) -> bool {
    compared == (if stored is None { None } else { expected })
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

/// This expiry may be judged and has one judgement.
#[verifier::prophetic]
pub open spec fn single_expiry_answer<F: Fn(&str) -> bool>(readable: F, expiry: &str) -> bool {
    readable.requires((expiry,)) && !(readable.ensures((expiry,), true) && readable.ensures((expiry,), false))
}

/// The stored expiry has one judgement, and the expected one only after a readable or missing stored one.
#[verifier::prophetic]
pub open spec fn compared_expiry_answers<F: Fn(&str) -> bool>(
    stored: Option<OrdinaryCustody<'_>>, expected: Option<OrdinaryCustody<'_>>, readable: F,
) -> bool {
    &&& stored matches Some(stored) ==> single_expiry_answer(readable, stored.expiry)
    &&& expected is Some && (stored matches Some(stored) ==> readable.ensures((stored.expiry,), true))
        ==> single_expiry_answer(readable, expected->0.expiry)
}

}
