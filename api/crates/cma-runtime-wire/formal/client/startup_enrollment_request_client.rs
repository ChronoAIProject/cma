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

}
