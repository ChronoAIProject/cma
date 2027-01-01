use cma_sandbox_adapter::hosted_provider_desktop_policy::*;

#[test]
fn original_desktop_authority_rules() {
    assert!(desktop_challenge_room(true, 127, false));
    assert!(!desktop_challenge_room(true, 128, false));
    assert!(desktop_challenge_room(false, 15, false));
    assert!(!desktop_challenge_room(false, 16, false));
    assert!(!desktop_challenge_room(false, 0, true));
    assert!(desktop_challenge_duration(10_000));
    assert!(!desktop_challenge_duration(9_999));
    assert!(!desktop_challenge_duration(10_001));
    let original = DesktopSessionRef {
        sandbox: "s",
        runtime: "r",
        session: "c",
        boot: Some("b"),
        epoch: 7,
    };
    assert!(desktop_same_session(original, original));
    assert!(!desktop_same_session(
        original,
        DesktopSessionRef {
            epoch: 8,
            ..original
        }
    ));
    assert!(!desktop_same_session(
        original,
        DesktopSessionRef {
            boot: None,
            ..original
        }
    ));
    assert!(desktop_renewal_allowed(
        false,
        original,
        original,
        (2, 5),
        (2, 5)
    ));
    assert!(!desktop_renewal_allowed(
        false,
        original,
        original,
        (2, 5),
        (1, 5)
    ));
    assert!(!desktop_renewal_allowed(
        false,
        original,
        original,
        (2, 5),
        (2, 4)
    ));
    assert!(!desktop_renewal_allowed(
        true,
        original,
        original,
        (2, 5),
        (3, 6)
    ));
    assert!(desktop_pending_matches(
        ("n", 10000),
        ("n", 10000),
        "r",
        "r",
        "r",
        Some("s"),
        "s"
    ));
    assert!(!desktop_pending_matches(
        ("n", 10000),
        ("n", 9999),
        "r",
        "r",
        "r",
        Some("s"),
        "s"
    ));
    assert!(!desktop_pending_matches(
        ("n", 10000),
        ("n", 10000),
        "r",
        "other",
        "r",
        Some("s"),
        "s"
    ));
    assert!(!desktop_pending_matches(
        ("n", 10000),
        ("n", 10000),
        "r",
        "r",
        "r",
        None,
        "s"
    ));
    assert_eq!(
        desktop_boot_route(Some("ready"), Some("b"), None),
        DesktopBootRoute::ProveLegacy
    );
    assert_eq!(
        desktop_boot_route(Some("ready"), Some("b"), Some(None)),
        DesktopBootRoute::Refuse
    );
    assert_eq!(
        desktop_boot_route(Some("ready"), Some("b"), Some(Some("other"))),
        DesktopBootRoute::Refuse
    );
    assert_eq!(
        desktop_boot_route(Some("ready"), Some("b"), Some(Some("b"))),
        DesktopBootRoute::Ready
    );
    assert_eq!(
        desktop_boot_route(None, None, None),
        DesktopBootRoute::Refuse
    );
    assert_eq!(desktop_ready_route(None), DesktopReadyRoute::Ready);
    assert_eq!(desktop_ready_route(Some(None)), DesktopReadyRoute::Refuse);
    assert_eq!(
        desktop_ready_route(Some(Some("restarting"))),
        DesktopReadyRoute::Starting
    );
    assert_eq!(
        desktop_ready_route(Some(Some("failed"))),
        DesktopReadyRoute::Failed
    );
    assert_eq!(
        desktop_http_refusal(Some("starting"), true),
        DesktopReadyRoute::Starting
    );
    assert_eq!(
        desktop_http_refusal(Some("starting"), false),
        DesktopReadyRoute::Refuse
    );
    assert_eq!(
        desktop_http_refusal(Some("failed"), false),
        DesktopReadyRoute::Failed
    );
    assert!(desktop_handshake_failed(Some(503), true));
    assert!(!desktop_handshake_failed(Some(404), true));
    assert!(!desktop_handshake_failed(Some(503), false));
    assert!(desktop_diagnostic_body_allowed(1024));
    assert!(!desktop_diagnostic_body_allowed(1025));
    assert_eq!(
        desktop_diagnostic_code(Some("desktop_unavailable")),
        Some("desktop_unavailable")
    );
    assert_eq!(
        desktop_diagnostic_code(Some("desktop_ownership_stale")),
        Some("desktop_ownership_stale")
    );
    assert_eq!(
        desktop_diagnostic_code(Some("desktop_ownership_unavailable")),
        Some("desktop_ownership_unavailable")
    );
    assert_eq!(desktop_diagnostic_code(Some("foreign")), None);
    assert!(desktop_native_pod_ready(Some("id"), Some(0)));
    assert!(!desktop_native_pod_ready(Some(""), Some(0)));
    assert!(!desktop_native_pod_ready(Some("id"), Some(-1)));
    assert!(desktop_revocation_released(Some(true)));
    assert!(!desktop_revocation_released(Some(false)));
    assert!(!desktop_revocation_released(None));
    assert!(desktop_challenge_matches(("n", 10000), ("n", 10000)));
    assert!(!desktop_challenge_matches(("n", 10000), ("n", 9999)));
    assert!(desktop_live_observation(false, Some(true)));
    assert!(!desktop_live_observation(true, Some(true)));
    assert!(!desktop_live_observation(false, None));
}
