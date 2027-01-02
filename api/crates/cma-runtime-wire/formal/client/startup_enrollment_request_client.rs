use cma_runtime_wire::open_agent_plan::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_startup_enrollment_request(operation: &str) {
    proof { reveal_strlit("slot"); reveal_strlit("other"); reveal_strlit("old"); reveal_strlit("same"); }
    let expected = NumberedOpenIdentity {
        operation, slot: "slot", previous_conversation: Some("old"),
    };
    let foreign = NumberedOpenIdentity {
        operation, slot: "other", previous_conversation: Some("old"),
    };
    let source = 3u8;
    let attachment = 5u8;
    let existing = 7u8;
    let preattached = startup_enrollment_request(Some(&existing), Some(&source), expected, Some((expected, &attachment)), None);
    let unavailable = startup_enrollment_request(None::<&u8>, None::<&u8>, expected, Some((expected, &attachment)), None);
    let mismatched = startup_enrollment_request(None::<&u8>, Some(&source), expected, Some((foreign, &attachment)), None);
    let digest = startup_enrollment_request(None::<&u8>, Some(&source), expected, Some((expected, &attachment)), None);
    let exact = startup_enrollment_request(None::<&u8>, Some(&source), expected, Some((expected, &attachment)), Some(("same", "same")));
    let changed = startup_enrollment_request(None::<&u8>, Some(&source), expected, Some((expected, &attachment)), Some(("old", "other")));
    assert(preattached is Refuse && unavailable is Bypass && mismatched is Refuse && changed is Refuse);
    let ghost canonical = cma_runtime_wire::provider_finality::provider_finality_digest_rule(operation.spec_bytes());
    assert((digest matches StartupEnrollmentRequest::ReadDigest(read) && read == &attachment) <==> canonical); // checks startup_enrollment_request_result with startup_enrollment_request_client::check_startup_enrollment_request in startup_enrollment_request::hosted_enrollment_preserves_original_request_and_digest
    assert((exact matches StartupEnrollmentRequest::ValidateOptions(read) && read == &attachment)
        <==> (digest is ReadDigest));
}

pub fn check_startup_binding_identity() {
    proof {
        reveal_strlit("runtime");
        reveal_strlit("slot");
        reveal_strlit("digest");
        reveal_strlit("different");
    }
    let exact = StartupBindingIdentity {
        runtime: "runtime", slot: "slot", request_sha256: "digest", authority_fence: 17,
    };
    let original = startup_binding_identity(exact, exact);
    let runtime = startup_binding_identity(exact, StartupBindingIdentity { runtime: "different", ..exact });
    let slot = startup_binding_identity(exact, StartupBindingIdentity { slot: "different", ..exact });
    let digest = startup_binding_identity(exact, StartupBindingIdentity { request_sha256: "different", ..exact });
    let fence = startup_binding_identity(exact, StartupBindingIdentity { authority_fence: 18, ..exact });
    assert(original && !runtime && !slot && !digest && !fence); // checks startup_binding_identity_result with startup_enrollment_request_client::check_startup_binding_identity in startup_enrollment_request::returned_binding_keeps_all_four_request_coordinates
}

pub fn check_startup_binding_conversation() {
    proof { reveal_strlit("original"); reveal_strlit("different"); }
    let initial = startup_binding_conversation(None, None, None);
    let retained = startup_binding_conversation(Some("original"), Some("original"), None);
    let reopened = startup_binding_conversation(Some("original"), Some("different"), Some("original"));
    let unknown = startup_binding_conversation(Some("original"), None, None);
    let different = startup_binding_conversation(Some("original"), Some("different"), Some("different"));
    assert(initial && retained && reopened && !unknown && !different); // checks startup_binding_conversation_result with startup_enrollment_request_client::check_startup_binding_conversation in startup_enrollment_request::continuation_requires_the_original_retained_or_reopened_conversation
}

}
