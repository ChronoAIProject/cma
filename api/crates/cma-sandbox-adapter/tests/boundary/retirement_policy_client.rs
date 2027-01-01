use cma_sandbox_adapter::retirement_policy::*;

#[test]
fn native_retirement_matches_raw_authority() {
    let receiver = RetirementReceiverFields {
        uid: "uid",
        container_id: None,
        restart_count: None,
    };
    assert_eq!(retirement_route(Some(receiver)), RetirementRoute::Uid);
    let typed = RetirementReceiverFields {
        container_id: Some("container"),
        ..receiver
    };
    assert_eq!(retirement_route(Some(typed)), RetirementRoute::Typed);
    let partial = RetirementReceiverFields {
        restart_count: Some(0),
        ..receiver
    };
    assert_eq!(retirement_route(Some(partial)), RetirementRoute::Typed);
    assert_eq!(retirement_route(None), RetirementRoute::None);
    assert!(retirement_receiver_matches(typed, typed));
    assert!(!retirement_receiver_matches(receiver, typed));
    assert!(!retirement_receiver_matches(partial, typed));
    assert!(retirement_legacy_scope_matches(None, "scope"));
    assert!(retirement_legacy_scope_matches(Some("scope"), "scope"));
    assert!(!retirement_legacy_scope_matches(Some("foreign"), "scope"));
    assert!(retirement_probe_allowed(false));
    assert!(!retirement_probe_allowed(true));
    assert!(retirement_has_version(Some("0")));
    assert!(!retirement_has_version(Some("")));
    assert!(!retirement_has_version(None));
    assert!(retirement_volume_absence_allowed(true, false));
    assert!(!retirement_volume_absence_allowed(true, true));
    assert!(!retirement_volume_absence_allowed(false, false));
    assert!(!retirement_volume_absence_allowed(false, true));
    assert!(retirement_identity_field_matches(Some("exact"), "exact"));
    assert!(!retirement_identity_field_matches(Some("foreign"), "exact"));
    assert!(!retirement_identity_field_matches(None, "exact"));
    let expected = ("name", "uid", "logical", "2", "home");
    let matching = (
        "name",
        Some("uid"),
        Some("logical"),
        Some("2"),
        Some("home"),
        Some("home"),
    );
    assert!(retirement_identity_fields_match(matching, expected));
    for observed in [
        (
            "foreign", matching.1, matching.2, matching.3, matching.4, matching.5,
        ),
        (
            matching.0, None, matching.2, matching.3, matching.4, matching.5,
        ),
        (
            matching.0,
            matching.1,
            Some("wrong"),
            matching.3,
            matching.4,
            matching.5,
        ),
        (
            matching.0,
            matching.1,
            matching.2,
            Some("3"),
            matching.4,
            matching.5,
        ),
        (
            matching.0,
            matching.1,
            matching.2,
            matching.3,
            Some("other"),
            matching.5,
        ),
        (
            matching.0, matching.1, matching.2, matching.3, matching.4, None,
        ),
    ] {
        assert!(!retirement_identity_fields_match(observed, expected));
    }
    for (raw, expected) in [
        (b"0\n".as_slice(), Some(false)),
        (b"1\n".as_slice(), Some(true)),
        (b"2\n".as_slice(), None),
        (b"1".as_slice(), None),
        (b"1\n\n".as_slice(), None),
        (b"1\r".as_slice(), None),
        (b"".as_slice(), None),
    ] {
        assert_eq!(retirement_socket_result(raw), expected);
    }
}

#[tokio::test]
async fn uid_only_retirement_requires_a_version_before_either_delete() {
    use cma_sandbox_adapter::retirement::{retire_exact, RetirementError};
    use std::{cell::RefCell, future::ready};

    for version in [None, Some(""), Some("7")] {
        let member = serde_json::from_value(serde_json::json!({
            "apiVersion":"agents.x-k8s.io/v1beta1", "kind":"Sandbox",
            "metadata":{"name":"member","uid":"member-uid","resourceVersion":version},
        }))
        .unwrap();
        let effects = RefCell::new(Vec::new());
        let observe = &effects;
        let actual: Result<(), RetirementError> = retire_exact(
            ready(Ok(Some(member))),
            Some(RetirementReceiverFields {
                uid: "pod-uid",
                container_id: None,
                restart_count: None,
            }),
            false,
            async |present| {
                assert!(present);
                Ok(())
            },
            async |_| Ok(()),
            async |_| Ok("pod-uid".into()),
            async || panic!("UID-only retirement skips the spec read"),
            |_, _| panic!("UID-only retirement skips the spec check"),
            async { panic!("running UID-only retirement does not prove stopped Pods") },
            async { panic!("UID-only retirement does not read a typed receiver") },
            async {
                effects.borrow_mut().push("claim");
                Ok(())
            },
            |member| async move {
                assert_eq!(
                    member.unwrap().metadata.resource_version.as_deref(),
                    version
                );
                observe.borrow_mut().push("member");
                Ok(())
            },
        )
        .await;
        if version == Some("7") {
            actual.unwrap();
            assert_eq!(*effects.borrow(), ["claim", "member"]);
        } else {
            assert!(matches!(
                actual,
                Err(RetirementError::Rejected(
                    "missing retirement resource version"
                ))
            ));
            assert!(effects.borrow().is_empty());
        }
    }
}

#[tokio::test]
async fn retirement_finality_checks_the_member_again_after_other_absences() {
    use cma_sandbox_adapter::retirement::{verify_retired, RetirementError};
    use std::{cell::RefCell, future::ready};

    for (first_present, second_present) in [(true, false), (false, true), (false, false)] {
        let observations = RefCell::new(Vec::new());
        let result: Result<(), RetirementError> = verify_retired(
            async {
                observations.borrow_mut().push("home");
                Ok(())
            },
            || {
                let first = observations.borrow().last() == Some(&"home");
                observations
                    .borrow_mut()
                    .push(if first { "first" } else { "second" });
                let present = if first { first_present } else { second_present };
                ready(Ok(present.then(|| {
                    serde_json::from_value(serde_json::json!({
                        "apiVersion":"agents.x-k8s.io/v1beta1", "kind":"Sandbox",
                        "metadata":{"name":"member","uid":"uid"},
                    }))
                    .unwrap()
                })))
            },
            async {
                observations.borrow_mut().push("wait member");
                Ok(())
            },
            async {
                observations.borrow_mut().push("wait Claim");
                Ok(())
            },
            async {
                observations.borrow_mut().push("volumes");
                Ok(())
            },
        )
        .await;
        if first_present {
            assert!(matches!(
                result,
                Err(RetirementError::Unavailable(
                    "retiring runtime is still present"
                ))
            ));
            assert_eq!(*observations.borrow(), ["home", "first"]);
        } else {
            if second_present {
                assert!(matches!(
                    result,
                    Err(RetirementError::Unavailable(
                        "runtime appeared during finality observation"
                    ))
                ));
            } else {
                result.unwrap();
            }
            assert_eq!(
                *observations.borrow(),
                [
                    "home",
                    "first",
                    "wait member",
                    "wait Claim",
                    "volumes",
                    "second"
                ]
            );
        }
    }
}

#[test]
fn hosted_retirement_probe_keeps_the_original_receiver() {
    let original = RetirementReceiverFields { uid: "pod", container_id: None, restart_count: None };
    let different = RetirementReceiverFields { uid: "other", ..original };
    let changed_container = RetirementReceiverFields { container_id: Some("proc"), ..original };
    let changed_restart = RetirementReceiverFields { restart_count: Some(0), ..original };
    assert_eq!(hosted_retirement_probe_result(Some((original, true)), original), Some(true));
    assert_eq!(hosted_retirement_probe_result(Some((original, false)), original), Some(false));
    assert_eq!(hosted_retirement_probe_result(Some((different, true)), original), None);
    assert_eq!(hosted_retirement_probe_result(Some((changed_container, true)), original), None);
    assert_eq!(hosted_retirement_probe_result(Some((changed_restart, true)), original), None);
    assert_eq!(hosted_retirement_probe_result(None, original), None);
}
