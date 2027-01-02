use cma_runtime_wire::open_agent_plan::{
    startup_binding_conversation, startup_binding_identity, startup_enrollment_request,
    NumberedOpenIdentity, StartupBindingIdentity, StartupEnrollmentRequest::*,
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

#[test]
fn returned_binding_keeps_all_four_request_coordinates() {
    let expected = StartupBindingIdentity {
        runtime: "runtime",
        slot: "slot",
        request_sha256: "stored",
        authority_fence: 17,
    };
    assert!(startup_binding_identity(expected, expected));
    for foreign in [
        StartupBindingIdentity {
            runtime: "different",
            ..expected
        },
        StartupBindingIdentity {
            slot: "different",
            ..expected
        },
        StartupBindingIdentity {
            request_sha256: "different",
            ..expected
        },
        StartupBindingIdentity {
            authority_fence: 18,
            ..expected
        },
    ] {
        assert!(!startup_binding_identity(expected, foreign));
    }
}

#[test]
fn continuation_requires_the_original_retained_or_reopened_conversation() {
    assert!(startup_binding_conversation(None, Some("different"), None));
    assert!(startup_binding_conversation(
        Some("original"),
        Some("original"),
        None
    ));
    assert!(startup_binding_conversation(
        Some("original"),
        Some("different"),
        Some("original")
    ));
    assert!(!startup_binding_conversation(Some("original"), None, None));
    assert!(!startup_binding_conversation(
        Some("original"),
        Some("different"),
        Some("different")
    ));
}
