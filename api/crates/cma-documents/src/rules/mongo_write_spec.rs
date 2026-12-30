verus! {

pub open spec fn document_attempts_result(result: [u32; 5]) -> bool {
    result@ == seq![0u32, 1u32, 2u32, 3u32, 4u32]
}

pub open spec fn write_failure_result(failure: WriteFailure, result: Result<(), DocumentError>) -> bool {
    &&& (result == Ok(())) == (failure == (WriteFailure::Driver { confirmed_retry: true }))
    &&& (failure == (WriteFailure::Driver { confirmed_retry: false })) ==> result == Err(DocumentError::Unavailable)
    &&& match failure {
        WriteFailure::Domain(error) => result == Err(error),
        WriteFailure::Driver { .. } => true,
    }
}

pub open spec fn document_write_action_result(
    staged: Result<bool, WriteFailure>,
    result: DocumentWriteAction,
) -> bool {
    &&& (result is Commit) == (staged == Ok(true))
    &&& (result is AbortAndRetry) == (staged == Err(WriteFailure::Driver { confirmed_retry: true }))
    &&& staged == Ok(false) ==> result == DocumentWriteAction::AbortAndReturn(Ok(false))
    &&& staged == Err(WriteFailure::Driver { confirmed_retry: false })
        ==> result == DocumentWriteAction::AbortAndReturn(Err(DocumentError::Unavailable))
    &&& match staged {
        Err(WriteFailure::Domain(error)) => result == DocumentWriteAction::AbortAndReturn(Err(error)),
        _ => true,
    }
}

pub open spec fn document_cas_result(
    document: &str, owner: &str, expected_revision: i64, result: DocumentCas,
) -> bool {
    &&& result.document@ == document@
    &&& result.owner@ == owner@
    &&& result.expected_revision == expected_revision
}

pub open spec fn owner_fence_result(owner_hash: &str, guard: OwnerFenceGuard, result: OwnerFence) -> bool {
    &&& result.owner_hash@ == owner_hash@
    &&& result.increment == 1
    &&& (result.schema == Some(1)) == (guard is Publication)
    &&& match guard {
        OwnerFenceGuard::Publication => result.expected_fence is None,
        OwnerFenceGuard::Settlement => result.expected_fence is None && result.schema is None,
        OwnerFenceGuard::Deletion(fence) => result.expected_fence == Some(fence) && result.schema is None,
    }
}

pub open spec fn tombstone_version_result(version: Option<i64>, result: bool) -> bool {
    result == (version == Some(2))
}

pub open spec fn publication_binding_result(
    namespace: bool, flag_present: bool, flag: Option<bool>, result: Result<bool, DocumentError>,
) -> bool {
    &&& (result == Ok(true)) == (namespace || flag_present && flag == Some(true))
    &&& (result == Ok(false)) == (!namespace && (!flag_present || flag == Some(false)))
    &&& (result == Err(DocumentError::Corrupt)) == (!namespace && flag_present && flag is None)
    &&& (result is Ok || result == Err(DocumentError::Corrupt))
}

pub open spec fn missing_source_marker_result(fenced: bool, result: Result<(), DocumentError>) -> bool {
    result == if fenced { Err(DocumentError::Corrupt) } else { Ok(()) }
}

pub open spec fn grant_selector_result(
    metadata: &super::DocumentView, revision: u64, recipient: &str,
    result: Result<GrantWrite, DocumentError>,
) -> bool {
    &&& (result == Err(DocumentError::Corrupt)) == (revision > i64::MAX as u64)
    &&& match result {
        Err(_) => revision > i64::MAX as u64,
        Ok(plan) => {
            &&& plan.document.document@ == metadata.id@
            &&& plan.document.owner@ == metadata.owner_subject@
            &&& plan.document.expected_revision as int == revision as int
            &&& plan.recipient@ == recipient@
        },
    }
}

}
