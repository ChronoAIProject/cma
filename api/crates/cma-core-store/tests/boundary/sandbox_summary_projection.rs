use cma_core_store::sandbox_summary_projection::rules::{
    summary_nullable_matches, summary_pending_matches, summary_shape_allowed,
    summary_uses_full_root, SummaryMirror, SummaryShape,
};
use cma_sandbox_domain::status::SandboxStatus;

#[test]
fn summary_validation_keeps_the_original_projection_limits() {
    assert!(summary_uses_full_root(Some(true)));
    assert!(!summary_uses_full_root(Some(false)));
    assert!(!summary_uses_full_root(None));
    let paused = SummaryShape {
        revision: 1,
        name_bytes: 64,
        has_name: true,
        max_workspaces: 16,
        max_agents: 1,
        status: SandboxStatus::Paused,
        has_failure: false,
        has_runtime: false,
        has_retired_at: false,
    };
    assert!(summary_shape_allowed(paused));
    assert!(!summary_shape_allowed(SummaryShape {
        revision: 0,
        ..paused
    }));
    assert!(!summary_shape_allowed(SummaryShape {
        name_bytes: 65,
        ..paused
    }));
    assert!(!summary_shape_allowed(SummaryShape {
        has_name: false,
        ..paused
    }));
    assert!(!summary_shape_allowed(SummaryShape {
        max_workspaces: 17,
        ..paused
    }));
    assert!(!summary_shape_allowed(SummaryShape {
        max_agents: 0,
        ..paused
    }));
    assert!(!summary_shape_allowed(SummaryShape {
        has_runtime: true,
        ..paused
    }));
    assert!(!summary_shape_allowed(SummaryShape {
        has_failure: true,
        ..paused
    }));
    assert!(!summary_shape_allowed(SummaryShape {
        status: SandboxStatus::Failed,
        ..paused
    }));
    assert!(!summary_shape_allowed(SummaryShape {
        status: SandboxStatus::Retired,
        ..paused
    }));
    assert!(summary_nullable_matches(SummaryMirror::Null, None));
    assert!(!summary_nullable_matches(SummaryMirror::Unusable, None));
    assert!(summary_nullable_matches(
        SummaryMirror::Text("v4"),
        Some("v4")
    ));
    assert!(!summary_nullable_matches(
        SummaryMirror::Text("v5"),
        Some("v4")
    ));
    assert!(summary_pending_matches(Some(false), false));
    assert!(summary_pending_matches(Some(true), true));
    assert!(!summary_pending_matches(Some(false), true));
    assert!(!summary_pending_matches(None, false));
}
