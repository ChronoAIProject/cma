verus! {

pub open spec fn original_artifact_rule(requested: &OriginalFile, stored: &StoredArtifact, result: bool) -> bool {
    let requested_file = (requested.index, requested.name@, requested.media_type@, requested.size_bytes);
    let stored_file = (stored.file.index, stored.file.name@, stored.file.media_type@, stored.file.size_bytes);
    let preserves_file = requested_file == stored_file && requested.source_digest@ == stored.file.source_digest@;
    let has_original_content = stored.original && stored.text_digest.is_none() && stored.content_digest@ == requested.source_digest@;
    &&& result ==> preserves_file
    &&& result ==> has_original_content
    &&& preserves_file && has_original_content ==> result
}

pub open spec fn continuation_source_rule(stored: &StoredSource, requested: &ContinuationSource, result: ContinuationReadiness) -> bool {
    let (window, supplement_parent, resume_binding) = match requested {
        ContinuationSource::Supplement { parent_fingerprint, source } => (*source, Some(parent_fingerprint@), None),
        ContinuationSource::Resume { binding_generation, source } => (*source, None, Some(*binding_generation)),
    };
    let same_generation = window.generation == stored.source_generation;
    let same_expiry = window.expires_at == stored.source_expires_at;
    let bound_to_supplement = supplement_parent == Some(stored.parent_fingerprint@) && same_generation && same_expiry;
    let bound_to_resume = resume_binding == Some(stored.binding_generation) && same_generation && same_expiry;
    let supplement = supplement_parent.is_some();
    &&& result is Ready ==> stored.has_receipt && (bound_to_supplement || bound_to_resume)
    &&& result is NotReady ==> supplement && !stored.has_receipt
    &&& result is Conflict ==> supplement && stored.has_receipt && !bound_to_supplement
    &&& result is Forbidden ==> !supplement && !(stored.has_receipt && bound_to_resume)
}

pub open spec fn supplement_index_rule(requested: u8, descriptor: u8, result: bool) -> bool {
    &&& result ==> requested == descriptor
    &&& requested == descriptor ==> result
}

pub open spec fn rendered_digest_rule(expected: Option<&str>, computed: &str, result: bool) -> bool {
    let retained = match expected { Some(expected) => Some(expected@), None => None };
    &&& result ==> retained == Some(computed@)
    &&& retained == Some(computed@) ==> result
}

pub open spec fn artifact_slot_rule(index: &str, kind: MediaContinuationKind, result: &String) -> bool {
    result@ == index@ + ":"@ + super::protocol::media_continuation_kind_tag(kind)
}

pub open spec fn artifact_slot_match_rule(index: &str, kind: MediaContinuationKind, observed: &str, result: bool) -> bool {
    let binds_slot = observed@ == index@ + ":"@ + super::protocol::media_continuation_kind_tag(kind);
    &&& result ==> binds_slot
    &&& binds_slot ==> result
}

pub open spec fn append_continuation_rule(before: Seq<char>, after: Seq<char>, part: Option<&str>, result: bool) -> bool {
    match part {
        None => !result && after == before,
        Some(part) => result && after == before + part@,
    }
}

pub open spec fn retained_continuation_proof_rule<Proof>(
    proof: Option<&Proof>,
    check: ContinuationProofCheck<Proof>,
) -> bool {
    match check {
        ContinuationProofCheck::Ordinary => proof is None,
        ContinuationProofCheck::Validate(retained) => proof == Some(retained),
    }
}

pub open spec fn source_guard_retry_rule(error: SourceGuardFailure, result: bool) -> bool {
    &&& result ==> !(error is Refused)
    &&& !(error is Refused) ==> result
}

pub open spec fn upload_source_guard_retry_rule(error: SourceGuardFailure, result: bool) -> bool {
    result == (error is Unavailable)
}

} // verus!
