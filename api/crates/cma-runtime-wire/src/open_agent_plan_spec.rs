use crate::{byte_sink::digest_matches_rule, provider_finality::provider_finality_digest_rule};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn open_agent_plan_admission_result(
    operation: &str, digests: Option<(&str, &str)>, directory: &str, expected: &str,
    action: OpenAgentPlanAdmission,
) -> bool {
    let key = provider_finality_digest_rule(operation.spec_bytes());
    let matches = digests matches Some((stored, computed))
        && digest_matches_rule(stored@, computed@) && directory@ == expected@;
    &&& (action is ReadDigest <==> key && digests is None)
    &&& (action is Render <==> key && matches)
    &&& (action is Refuse <==> !key || (digests is Some && !matches))
}

pub open spec fn startup_enrollment_request_result<Attachment, Source: ?Sized, Capability>(
    preattached: Option<&Capability>, source: Option<&Source>, expected: NumberedOpenIdentity<'_>,
    attachment: Option<(NumberedOpenIdentity<'_>, &Attachment)>, digests: Option<(&str, &str)>,
    step: StartupEnrollmentRequest<'_, Attachment>,
) -> bool {
    let offered = preattached is None && source is Some && attachment is Some;
    let seen = attachment->Some_0.0;
    let conversations = (seen.previous_conversation is None && expected.previous_conversation is None)
        || (seen.previous_conversation matches Some(seen)
            && (expected.previous_conversation matches Some(expected) && seen@ == expected@));
    let bound = offered && (seen.operation@, seen.slot@) == (expected.operation@, expected.slot@)
        && provider_finality_digest_rule(expected.operation.spec_bytes()) && conversations;
    let exact_digest = digests matches Some((stored, computed)) && digest_matches_rule(stored@, computed@);
    &&& (step is Bypass <==> preattached is None && (source is None || attachment is None))
    &&& (step is ReadDigest <==> bound && digests is None)
    &&& (step is ValidateOptions <==> bound && exact_digest)
    &&& (step matches StartupEnrollmentRequest::ReadDigest(read) ==> read == attachment->Some_0.1)
    &&& (step matches StartupEnrollmentRequest::ValidateOptions(read) ==> read == attachment->Some_0.1)
    &&& (step is Refuse <==> preattached is Some || (offered && !bound)
        || (bound && digests is Some && !exact_digest))
}

pub open spec fn startup_binding_identity_result(
    expected: StartupBindingIdentity<'_>, observed: StartupBindingIdentity<'_>, matches: bool,
) -> bool {
    matches <==> (expected.runtime@, expected.slot@, expected.request_sha256@, expected.authority_fence)
        == (observed.runtime@, observed.slot@, observed.request_sha256@, observed.authority_fence)
}

pub open spec fn startup_binding_conversation_result(
    requested: Option<&str>, retained: Option<&str>, reopened: Option<&str>, allowed: bool,
) -> bool {
    let exact_retained = retained matches Some(conversation) && conversation@ == requested->Some_0@;
    let exact_reopened = reopened matches Some(conversation) && conversation@ == requested->Some_0@;
    allowed <==> requested is None || (requested is Some && (exact_retained || exact_reopened))
}

}
