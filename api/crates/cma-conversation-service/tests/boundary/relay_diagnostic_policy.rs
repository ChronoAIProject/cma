use cma_conversation_service::relay_diagnostic_policy::{
    diagnostic_live_id, diagnostic_peer_surface, diagnostic_request_version,
    internal_diagnostic_surface, public_diagnostic_surface, relay_diagnostic_target,
    relay_recovery_outcome, DiagnosticSurface, InternalDiagnostic,
};

#[test]
fn reports_absent_status_and_the_complete_success_range() {
    assert_eq!(relay_recovery_outcome(None), "started");
    for (code, outcome) in [
        (199, "refused"),
        (200, "recovered"),
        (204, "recovered"),
        (299, "recovered"),
        (300, "refused"),
        (503, "refused"),
    ] {
        assert_eq!(relay_recovery_outcome(Some(code)), outcome);
    }
}

#[test]
fn records_the_exact_surface_and_only_503_for_three_surfaces() {
    use DiagnosticSurface::*;

    for surface in [PeerControl, Settings, Skills] {
        assert_eq!(relay_diagnostic_target::<u64>(surface, 429), None);
        assert_eq!(relay_diagnostic_target::<u64>(surface, 502), None);
        assert_eq!(relay_diagnostic_target::<u64>(surface, 503), Some(surface));
        assert_eq!(relay_diagnostic_target::<u64>(surface, 504), None);
    }
    for surface in [Environment, FileRead, FileWrite, PeerLive(71)] {
        assert_eq!(relay_diagnostic_target(surface, 429), Some(surface));
        assert_eq!(relay_diagnostic_target(surface, 503), Some(surface));
    }
}

#[test]
fn uses_only_the_public_methods_and_exact_operations() {
    use DiagnosticSurface::*;

    for (method, operation, surface) in [
        ("GET", "environment", Some(Environment)),
        ("HEAD", "environment", None),
        ("GET", "skills", Some(Skills)),
        ("HEAD", "skills", Some(Skills)),
        ("POST", "skills", None),
        ("PATCH", "settings", Some(Settings)),
        ("GET", "settings", None),
        ("POST", "files", Some(FileWrite)),
        ("GET", "files", None),
        ("HEAD", "files/content", Some(FileRead)),
        ("GET", "files/tree", Some(FileRead)),
        ("GET", "files/download", Some(FileRead)),
        ("GET", "files/tree/extra", None),
    ] {
        assert_eq!(
            public_diagnostic_surface::<()>(method, Some(operation)),
            surface
        );
    }
    assert_eq!(public_diagnostic_surface::<()>("GET", None), None);
}

#[test]
fn uses_only_the_internal_methods_and_exact_prefixes() {
    use InternalDiagnostic::*;

    for (method, path, surface) in [
        ("GET", "/internal/agent-manager/v1/live/", Some(Live)),
        ("GET", "/internal/agent-manager/v1/live/id", Some(Live)),
        ("HEAD", "/internal/agent-manager/v1/live/id", None),
        ("GET", "/internal/agent-manager/v1/live", None),
        ("POST", "/internal/agent-manager/v1/control/", Some(Control)),
        (
            "POST",
            "/internal/agent-manager/v1/control/id",
            Some(Control),
        ),
        ("GET", "/internal/agent-manager/v1/control/id", None),
        ("POST", "/internal/agent-manager/v1/control-room/id", None),
    ] {
        assert_eq!(
            internal_diagnostic_surface(method, path.as_bytes()),
            surface
        );
    }
}

#[test]
fn respects_the_parsed_uuid_version_and_exact_peer_surface() {
    use DiagnosticSurface::*;

    for version in [0, 1, 3, 5, 7, 8, usize::MAX] {
        assert!(!diagnostic_request_version(version));
    }
    assert!(diagnostic_request_version(4));
    assert_eq!(diagnostic_live_id(PeerLive(73)), Some(73));
    assert_eq!(diagnostic_live_id::<u64>(PeerControl), None);
    assert!(diagnostic_peer_surface(PeerLive(73)));
    assert!(diagnostic_peer_surface::<u64>(PeerControl));
    for surface in [Environment, Skills, Settings, FileRead, FileWrite] {
        assert!(!diagnostic_peer_surface::<u64>(surface));
        assert_eq!(diagnostic_live_id::<u64>(surface), None);
    }
}
