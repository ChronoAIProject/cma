verus! {

pub open spec fn upload_record_shape_rule(shape: UploadRecordShape, result: bool) -> bool {
    let same_id = shape.id@ == shape.derived_id@;
    let fingerprint = shape.parent_fingerprint_bytes == 64;
    let original = shape.original && !shape.has_derived_digest;
    let expiry = shape.source_expiry > 0;
    let revision = shape.binding_generation > 0 && (match shape.source_generation { Some(revision) => revision > 0, None => true });
    &&& result ==> same_id
    &&& result ==> fingerprint && original
    &&& result ==> expiry && revision
    &&& same_id && fingerprint && original && expiry && revision ==> result
}

pub open spec fn exact_attachment_receipt_rule(expected: &AttachmentReceiptFields, observed: &AttachmentReceiptFields, result: bool) -> bool {
    let same_identity = (expected.id@, expected.agent@, expected.name@) == (observed.id@, observed.agent@, observed.name@);
    let same_file = (expected.size_bytes, expected.media_type@, expected.digest@) == (observed.size_bytes, observed.media_type@, observed.digest@);
    let same_path = expected.path@ == observed.path@;
    &&& result ==> same_identity && same_file
    &&& result ==> same_path
    &&& same_identity && same_file && same_path ==> result
}

pub open spec fn retained_upload_receipt_rule(
    retained: &Option<(AttachmentReceiptFields, AttachmentReceiptFields)>,
    valid: bool,
) -> bool {
    match retained {
        None => valid,
        Some((expected, observed)) => exact_attachment_receipt_rule(expected, observed, valid),
    }
}

pub open spec fn upload_parent_binding_rule(expected: &UploadParentBinding, observed: &ObservedParentBinding, result: bool) -> bool {
    let identity = (expected.fingerprint@, expected.agent@) == (observed.fingerprint@, observed.agent@);
    let revision = observed.binding_generation == Some(expected.binding_generation);
    &&& result ==> identity
    &&& result ==> revision
    &&& identity && revision ==> result
}

pub open spec fn upload_size_rule(expected: u64, observed: u64, result: bool) -> bool {
    &&& result ==> observed == expected
    &&& observed == expected ==> result
}

pub open spec fn upload_digest_rule(expected: &str, observed: &str, result: bool) -> bool {
    &&& result ==> expected@ == observed@
    &&& expected@ == observed@ ==> result
}

pub open spec fn upload_body_admission_rule(
    expected_size: u64,
    observed_size: u64,
    expected_digest: &str,
    observed_digest: Option<&str>,
    result: Result<(), UploadBodyConflict>,
) -> bool {
    let matching_size = observed_size == expected_size;
    let matching_digest = match observed_digest {
        Some(digest) => digest@ == expected_digest@,
        None => false,
    };
    &&& result is Ok ==> matching_size && matching_digest
    &&& matching_size && matching_digest ==> result is Ok
}

pub open spec fn upload_action_rule(has_receipt: bool, result: UploadAction) -> bool {
    &&& result is RevalidateThenReplay ==> has_receipt
    &&& result is RevalidateThenWriteAndConfirm ==> !has_receipt
}

pub open spec fn media_access_observation_rule(
    source: MediaAccessSource,
    result: MediaAccessObservation,
) -> bool {
    &&& (result is StoreUnavailable) == (source is StoreUnavailable)
    &&& (result is StoreCorrupt) == (source is StoreCorrupt)
    &&& (result is StoreConflict) == (source is StoreConflict)
    &&& (result is MembershipUnavailable) == (source is MembershipUnavailable)
    &&& (result is RevalidationRequired) == (source is AccessRevalidationRequired)
}

pub open spec fn media_access_failure_rule(observed: MediaAccessObservation, result: MediaAccessFailure) -> bool {
    &&& result is Unavailable ==> !(observed is Refused)
    &&& result is Forbidden ==> observed is Refused
}

pub open spec fn media_upload_authority_rule<E>(
    observed: &UploadAuthorityFailure<E>,
    route: &UploadAuthorityRoute<E>,
) -> bool {
    match route {
        UploadAuthorityRoute::Unavailable => observed is CustodyUnavailable,
        UploadAuthorityRoute::Forbidden => observed is CustodyRefused,
        UploadAuthorityRoute::Resource(actual) => match observed {
            UploadAuthorityFailure::Resource(original) => *actual == *original,
            _ => false,
        },
    }
}

pub open spec fn media_supplement_admission_rule<E>(
    observed: &SupplementAdmissionFailure<E>,
    route: &SupplementAdmissionRoute<E>,
) -> bool {
    match route {
        SupplementAdmissionRoute::Unavailable => observed is LedgerUnavailable
            || observed is LedgerCorrupt || observed is LedgerQueueFull || observed is AuthorityUnavailable,
        SupplementAdmissionRoute::Conflict => observed is LedgerIdempotencyConflict || observed is LedgerConflict,
        SupplementAdmissionRoute::Invalid => observed is Input,
        SupplementAdmissionRoute::Forbidden => observed is Refused,
        SupplementAdmissionRoute::Resource(actual) => match observed {
            SupplementAdmissionFailure::Resource(original) => *actual == *original,
            _ => false,
        },
    }
}

pub open spec fn media_writer_failure_rule<C>(observed: &AttachmentWriterFailure<C>, result: &MediaWriterFailure<C>) -> bool {
    let resource = match observed {
        AttachmentWriterFailure::Resource(error) => Some(error),
        _ => None,
    };
    match result {
        MediaWriterFailure::RuntimeCapacity(actual) => match observed {
            AttachmentWriterFailure::RuntimeCapacity(expected) => *actual == *expected,
            _ => false,
        },
        MediaWriterFailure::Invalid => observed is Invalid,
        MediaWriterFailure::TooLarge => observed is TooLarge,
        MediaWriterFailure::NotReady => observed is NotReady || observed is Unsupported,
        MediaWriterFailure::Conflict => observed is Conflict,
        MediaWriterFailure::Forbidden => match resource { Some(error) => *error is Forbidden, None => false },
        MediaWriterFailure::Unavailable => observed is Unavailable || match resource {
            Some(error) => *error is Unavailable,
            None => false,
        },
    }
}

pub open spec fn required_evidence_rule<T>(evidence: &Option<T>, purpose: MediaEvidence, result: &Result<T, MissingMediaEvidence>) -> bool {
    match result {
        Ok(value) => match evidence { Some(retained) => *retained == *value, None => false },
        Err(reason) => evidence.is_none() && match *reason {
            MissingMediaEvidence::NotFound => purpose is AttachmentLookup,
            MissingMediaEvidence::Unavailable => purpose is CompletedWrite,
            MissingMediaEvidence::NotReady => purpose is SupplementUpload,
            MissingMediaEvidence::Forbidden => purpose is ContinuationAuthority,
        },
    }
}

} // verus!
