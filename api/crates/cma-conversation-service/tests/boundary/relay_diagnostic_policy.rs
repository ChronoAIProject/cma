use cma_conversation_service::relay_diagnostic_policy::{
    relay_diagnostic_target, relay_recovery_outcome, DiagnosticSurface,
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
