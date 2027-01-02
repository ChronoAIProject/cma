use cma_runtime_wire::open_agent_plan::{
    startup_enrollment_request, NumberedOpenIdentity, StartupEnrollmentRequest::*,
};

#[test]
fn hosted_enrollment_preserves_original_request_and_digest() {
    let operation = "a".repeat(64);
    let source = 3u8;
    let request = 5u8;
    let preattached = 7u8;
    let expected = NumberedOpenIdentity {
        operation: &operation,
        slot: "slot",
        previous_conversation: Some("retained"),
    };
    let classify = |installed, offered, observation, digest| {
        startup_enrollment_request(installed, offered, expected, observation, digest)
    };
    assert_eq!(classify(Some(&preattached), None, None, None), Refuse);
    assert_eq!(
        classify(None, None, Some((expected, &request)), None),
        Bypass
    );
    assert_eq!(
        classify(None, Some(&source), Some((expected, &request)), None),
        ReadDigest(&request)
    );
    assert_eq!(
        classify(
            None,
            Some(&source),
            Some((expected, &request)),
            Some(("stored", "stored"))
        ),
        ValidateOptions(&request)
    );
    assert_eq!(
        classify(
            None,
            Some(&source),
            Some((expected, &request)),
            Some(("stored", "changed"))
        ),
        Refuse
    );
    for foreign in [
        NumberedOpenIdentity {
            operation: "foreign",
            ..expected
        },
        NumberedOpenIdentity {
            slot: "foreign",
            ..expected
        },
        NumberedOpenIdentity {
            previous_conversation: None,
            ..expected
        },
        NumberedOpenIdentity {
            previous_conversation: Some("foreign"),
            ..expected
        },
    ] {
        assert_eq!(
            classify(
                None,
                Some(&source),
                Some((foreign, &request)),
                Some(("stored", "stored"))
            ),
            Refuse
        );
    }
}
