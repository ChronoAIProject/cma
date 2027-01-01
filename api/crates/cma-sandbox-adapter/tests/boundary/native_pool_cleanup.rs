use cma_sandbox_adapter::{native_pool_cleanup::NativePoolMember, native_pool_cleanup_policy::*};

#[test]
fn native_pool_cleanup_uses_original_authority() {
    assert!(cleanup_plan_bound(false, 0));
    assert!(!cleanup_plan_bound(false, 1));
    assert!(cleanup_plan_bound(true, 16));
    assert!(!cleanup_plan_bound(true, 17));
    assert!(cleanup_unique_members(0, 0));
    assert!(cleanup_unique_members(3, 3));
    assert!(!cleanup_unique_members(3, 2));
    assert!(cleanup_name_matches("claim", "claim"));
    assert!(!cleanup_name_matches("claim", "other"));
    let names = ["other", "member", "member"];
    assert_eq!(cleanup_first_named_member(&names, "member"), Some(1));
    assert_eq!(cleanup_first_named_member(&names, "missing"), None);
    assert!(cleanup_recorded_uid(Some("old"), Some("old")));
    assert!(!cleanup_recorded_uid(Some("new"), Some("old")));
    assert!(!cleanup_recorded_uid(None, None));
    assert_eq!(
        claim_capture_route(None, ("claim", None)),
        ClaimCapture::Replace
    );
    assert_eq!(
        claim_capture_route(Some(("claim", None)), ("claim", Some("member"))),
        ClaimCapture::Replace
    );
    assert_eq!(
        claim_capture_route(Some(("claim", None)), ("claim", None)),
        ClaimCapture::Keep
    );
    assert_eq!(
        claim_capture_route(Some(("claim", Some("member"))), ("claim", None)),
        ClaimCapture::Refuse
    );
    assert_eq!(
        claim_capture_route(Some(("claim", Some("member"))), ("claim", Some("foreign"))),
        ClaimCapture::Refuse
    );
    assert_eq!(
        claim_capture_route(Some(("claim", None)), ("foreign", None)),
        ClaimCapture::Refuse
    );
    assert_eq!(
        cleanup_member_capture(("member", None), ("member", Some("pvc"))),
        MemberCapture::Capture
    );
    assert_eq!(
        cleanup_member_capture(("member", Some("pvc")), ("member", None)),
        MemberCapture::Keep
    );
    assert_eq!(
        cleanup_member_capture(("member", Some("pvc")), ("member", Some("new"))),
        MemberCapture::Refuse
    );
    assert_eq!(
        cleanup_member_capture(("member", None), ("new", None)),
        MemberCapture::Refuse
    );
    assert!(!cleanup_volume_replaced(None, "new"));
    assert!(!cleanup_volume_replaced(Some("old"), "old"));
    assert!(cleanup_volume_replaced(Some("old"), "new"));
    assert_eq!(cleanup_owned_volume_route(true, 0), VolumeRoute::Native);
    assert_eq!(cleanup_owned_volume_route(true, 1), VolumeRoute::Native);
    assert_eq!(cleanup_owned_volume_route(false, 0), VolumeRoute::Retained);
    assert_eq!(cleanup_owned_volume_route(false, 1), VolumeRoute::Owned);
    let exact = ("claim", "member", "pvc");
    assert!(retained_volume_identity(
        ("claim", "member", Some("pvc")),
        exact
    ));
    for wrong in [
        ("wrong", "member", Some("pvc")),
        ("claim", "wrong", Some("pvc")),
        ("claim", "member", Some("wrong")),
        ("claim", "member", None),
    ] {
        assert!(!retained_volume_identity(wrong, exact));
    }
    let prior = NativePoolMember::new("member".into(), "uid".into(), None);
    assert_eq!(
        serde_json::to_string(&prior).unwrap(),
        r#"{"name":"member","uid":"uid"}"#
    );
    let observed = NativePoolMember::new("member".into(), "uid".into(), Some("pvc".into()));
    assert_eq!(
        serde_json::to_string(&observed).unwrap(),
        r#"{"pvc_uid":"pvc","name":"member","uid":"uid"}"#
    );
    assert!(serde_json::from_str::<NativePoolMember>(
        r#"{"name":"member","uid":"uid","other":true}"#
    )
    .is_err());
}

#[tokio::test]
async fn cleanup_parents_preserves_cause_and_read_order() {
    use cma_sandbox_adapter::{lifecycle::LifecycleError, native_pool_cleanup::cleanup_parents};
    use http::{Method, Request, Response};
    use kube::{client::Body, Client};
    use serde_json::json;
    use std::{
        cell::Cell,
        convert::Infallible,
        future::ready,
        sync::{Arc, Mutex},
    };
    use tower::service_fn;

    for (cause, stop, guarded, before, after, claim_present, member_count, expected) in [
        (
            CleanupCause::PermanentRelease,
            true,
            false,
            false,
            false,
            false,
            0,
            None,
        ),
        (
            CleanupCause::Reclamation,
            false,
            false,
            false,
            false,
            true,
            0,
            Some("native claim deletion remains pending"),
        ),
        (
            CleanupCause::CreateRollback(11u8),
            false,
            true,
            false,
            false,
            false,
            1,
            Some("native member deletion remains pending"),
        ),
        (
            CleanupCause::CreateRollback(11u8),
            false,
            true,
            true,
            false,
            false,
            0,
            Some("native cleanup identities must be persisted first"),
        ),
        (
            CleanupCause::CreateRollback(11u8),
            false,
            true,
            false,
            true,
            false,
            0,
            Some("native cleanup discovered another member"),
        ),
    ] {
        let events = Arc::new(Mutex::new(Vec::new()));
        let provider_events = events.clone();
        let service = service_fn(move |request: Request<Body>| {
            let action = match *request.method() {
                Method::GET => "get member",
                Method::DELETE => "delete member",
                _ => panic!("unexpected provider call"),
            };
            assert!(request.uri().path().ends_with("/sandboxes/member"));
            provider_events.lock().unwrap().push(action);
            let object = json!({"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
                "metadata":{"name":"member","namespace":"fixture","uid":"member-uid","resourceVersion":"7"}});
            async move {
                Ok::<_, Infallible>(Response::new(Body::from(object.to_string().into_bytes())))
            }
        });
        let members = super::native_cleanup_inventory::dynamic(
            Client::new(service, "fixture"),
            "agents.x-k8s.io",
            "v1beta1",
            "Sandbox",
            "sandboxes",
        );
        let captured = [NativePoolMember::new(
            "member".into(),
            "member-uid".into(),
            None,
        )];
        let visits = Cell::new(0);
        let record = |event| events.lock().unwrap().push(event);
        let outcome: Result<_, LifecycleError> = cleanup_parents(
            &members,
            &1u8,
            Some(&"claim"),
            &captured,
            cause,
            || {
                let round = visits.get();
                visits.set(round + 1);
                if round == 0 {
                    record("first plan");
                    ready(Ok(if before { 2 } else { 1 }))
                } else {
                    record("second plan");
                    ready(Ok(if after { 2 } else { 1 }))
                }
            },
            |observed, original| observed == original,
            |member| {
                assert_eq!(member.name, "member");
                record("stop Pod");
                ready(Ok(()))
            },
            |claim, guard| {
                assert_eq!(*claim, "claim");
                assert_eq!(guard, guarded.then_some(11));
                record("delete Claim");
                ready(Ok(()))
            },
            |_, claim| {
                assert_eq!(*claim, "claim");
                record("qualify member");
                Ok(())
            },
            |guard| {
                assert_eq!(guard, 11);
                record("confirm guard");
                ready(Ok(()))
            },
            async {
                record("check Claim");
                Ok(claim_present)
            },
            |claim| {
                assert_eq!(*claim, "claim");
                record("check members");
                ready(Ok(member_count))
            },
        )
        .await;
        assert_eq!(outcome.unwrap(), expected);
        let mut expected_events = vec!["first plan"];
        if !before {
            if stop {
                expected_events.push("stop Pod");
            }
            expected_events.extend(["delete Claim", "get member", "qualify member"]);
            if guarded {
                expected_events.push("confirm guard");
            }
            expected_events.extend(["delete member", "second plan"]);
            if !after {
                expected_events.push("check Claim");
                if !claim_present {
                    expected_events.push("check members");
                }
            }
        }
        assert_eq!(*events.lock().unwrap(), expected_events);
    }
}
