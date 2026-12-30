verus! {

pub closed spec fn request_view<'a, T>(identity: &RequestIdentity<'a, T>) -> (u64, &'a T) {
    (identity.fence, identity.payload)
}

pub closed spec fn reply_view<'a, T>(evidence: &ReplyEvidence<'a, T>) -> (u64, &'a T) {
    (evidence.fence, evidence.payload)
}

pub open spec fn request_identity<T, P, A>(
    identity: RequestIdentity<'_, T>, envelope: &FencedRequest<T, P, A>,
) -> bool {
    request_view(&identity) == (envelope.authority_fence, &envelope.request)
}

pub open spec fn reply_evidence<T, S>(
    evidence: ReplyEvidence<'_, T>, envelope: &FencedReceipt<T, S>,
) -> bool {
    reply_view(&evidence) == (envelope.authority_fence, &envelope.receipt)
}

pub open spec fn request_parts<T>(identity: &RequestIdentity<'_, T>, parts: (u64, &T)) -> bool {
    request_view(identity) == parts
}

pub open spec fn reply_parts<T>(evidence: &ReplyEvidence<'_, T>, parts: (u64, &T)) -> bool {
    reply_view(evidence) == parts
}

}
