use cma_runtime_wire::home_request_equality::volume_request_equal;
use cma_runtime_wire::home_volume::volume_scope_text;
use cma_runtime_wire::provider_finality::{provider_finality_digest_rule, provider_finality_identifier_rule};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn home_attachment_validation_result<E>(receipt: Result<(), E>, original: &str, sandbox: &str, result: Result<(), HomeAttachmentRefusal<E>>) -> bool {
    match receipt {
        Err(error) => result == Err(HomeAttachmentRefusal::Receipt(error)),
        Ok(()) => if original@ == sandbox@ { result == Ok(()) } else { result == Err(HomeAttachmentRefusal::ForeignSandbox) },
    }
}

pub open spec fn home_provision_validation_result<E>(observed: HomeProvisionObservation<'_, E>, result: HomeProvisionAction<E>) -> bool {
    match observed {
        HomeProvisionObservation::Scope(Ok(())) => result is ReadAttachment,
        HomeProvisionObservation::Attachment(Ok(())) => result is ReadIdentity,
        HomeProvisionObservation::Scope(Err(error)) | HomeProvisionObservation::Attachment(Err(error)) => result == HomeProvisionAction::Refuse(error),
        HomeProvisionObservation::Identity { provider_scope, request_scope, operation, resource_version, response_digest } => {
            let foreign = request_scope matches Some(scope) && scope@ != provider_scope@;
            let valid = provider_finality_identifier_rule(operation@) && provider_finality_identifier_rule(resource_version@) && provider_finality_digest_rule(response_digest.spec_bytes());
            &&& (result is ForeignScope <==> foreign)
            &&& (result is InvalidIdentity <==> !foreign && !valid)
            &&& (result is Ready <==> !foreign && valid)
        },
    }
}

pub open spec fn home_provision_original_result<E>(validation: Result<(), E>, operation: (&str, &str), original: &HomeVolumeRequest, requested: &HomeVolumeRequest, native: bool, provider_scope: &str, result: bool) -> bool {
    result <==> validation is Ok && operation.0@ == operation.1@ && volume_request_equal(original, requested) && !native
        && (requested.scope matches Some(scope) && volume_scope_text(&scope) == provider_scope@)
}

}
