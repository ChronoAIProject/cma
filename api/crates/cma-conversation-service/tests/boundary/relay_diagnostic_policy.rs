use cma_conversation_service::relay_diagnostic_policy::{
    diagnostic_authorization, diagnostic_file_label, diagnostic_live_id, diagnostic_peer_surface,
    diagnostic_request_version, internal_diagnostic_surface, peer_write_operation,
    public_diagnostic_surface, relay_diagnostic_target, relay_recovery_outcome, DiagnosticSurface,
    InternalDiagnostic,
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

#[test]
fn writes_log_only_verified_qualified_operations() {
    for (verified, method, path, operation) in [
        (true, "PATCH", "/api/v1/agents/settings", Some("settings")),
        (
            true,
            "PATCH",
            "/api/v1/agents/a/preferences",
            Some("preferences"),
        ),
        (
            true,
            "POST",
            "/api/v1/agents/a/skills",
            Some("skill_install"),
        ),
        (
            true,
            "POST",
            "/api/v2/agents/a/controls",
            Some("response_control"),
        ),
        (
            true,
            "POST",
            "/api/v2/agents/a/send-now",
            Some("queued_interrupt"),
        ),
        (true, "POST", "/api/v1/agents/a/controls", None),
        (true, "PATCH", "/api/v1/agents/a/settings/", None),
        (false, "PATCH", "/api/v1/agents/settings", None),
    ] {
        assert_eq!(
            peer_write_operation(verified, method, path.as_bytes()),
            operation
        );
    }
}

#[test]
fn file_labels_and_authorization_events_keep_the_original_surface() {
    use DiagnosticSurface::*;

    assert_eq!(diagnostic_file_label::<u64>(FileRead), "read");
    assert_eq!(diagnostic_file_label::<u64>(FileWrite), "write");
    assert!(diagnostic_authorization::<u64>(Settings));
    assert!(diagnostic_authorization::<u64>(Skills));
    for surface in [Environment, FileRead, FileWrite, PeerLive(4), PeerControl] {
        assert!(!diagnostic_authorization(surface));
    }
}
