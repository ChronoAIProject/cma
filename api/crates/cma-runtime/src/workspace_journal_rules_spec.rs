use crate::enforcement::same_bytes;
use vstd::prelude::*;

verus! {
    pub open spec fn workspace_request_identity_rule(
        request: WorkspaceRequestIdentity, record: WorkspaceRequestIdentity, computed: Seq<u8>, result: bool,
    ) -> bool {
        result <==> same_bytes(request.digest@, computed)
            && same_bytes(request.operation@, record.operation@)
            && same_bytes(request.digest@, record.digest@)
            && same_bytes(request.workspace@, record.workspace@)
    }

    pub open spec fn workspace_request_name_rule(name: &[u8], result: bool) -> bool {
        crate::decisions::safe_component_name(name, result)
    }

    pub open spec fn workspace_prepare_depth_rule(depth: u32, result: bool) -> bool {
        result <==> 1 <= depth <= 1_000
    }

    pub open spec fn workspace_prepare_source_rule(
        source: WorkspacePrepareSource, allow_local: bool, result: WorkspacePrepareCheck,
    ) -> bool {
        match source {
            WorkspacePrepareSource::Init => result is Ready,
            WorkspacePrepareSource::Clone { url, reference } =>
                result == (WorkspacePrepareCheck::Git { url, reference, allow_local }),
            WorkspacePrepareSource::Snapshot { url, reference } =>
                result == (WorkspacePrepareCheck::Git { url, reference, allow_local: false }),
            WorkspacePrepareSource::Archive { url, commit } =>
                result == (WorkspacePrepareCheck::Archive { url, commit }),
        }
    }

    pub open spec fn workspace_optional_receipt_rule(observed: Option<bool>, result: bool) -> bool {
        result <==> observed.is_none() || observed == Some(true)
    }

    pub open spec fn workspace_stored_failure_rule(
        failure: Option<WorkspaceStoredFailure>, expected: Option<&[u8]>, result: WorkspaceFailureDisposition,
    ) -> bool {
        let valid = failure.is_some() && crate::admission::journal_failure_rule(
            failure.unwrap().code@, failure.unwrap().detail, failure.unwrap().retryable, expected, true,
        );
        &&& (result is Missing <==> failure.is_none())
        &&& (result is Retain <==> valid)
        &&& (result is Invalid <==> failure.is_some() && !valid)
    }

    pub open spec fn shared_move_component_rule<C>(component: Option<C>, result: Result<C, ()>) -> bool {
        &&& (result.is_err() <==> component.is_none())
        &&& (result.is_ok() ==> component == Some(result.unwrap()))
    }
}
