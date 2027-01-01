use cma_core_store::sandbox_summary_projection::rules::{
    summary_nullable_matches, summary_pending_matches, summary_row_accepted, summary_shape_allowed,
    summary_uses_full_root, SummaryMirror, SummaryRow, SummaryShape,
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

#[test]
fn a_projected_sandbox_needs_every_part_of_its_row() {
    let expected = ["sbx", "owner", "name", "active", "now", "due"];
    let row = SummaryRow {
        shape: SummaryShape {
            revision: 5,
            name_bytes: 4,
            has_name: true,
            max_workspaces: 4,
            max_agents: 4,
            status: SandboxStatus::Active,
            has_failure: false,
            has_runtime: true,
            has_retired_at: false,
        },
        credential_valid: true,
        created_at_read: true,
        update_parked: false,
        expected,
        observed: expected.map(Some),
        stored_revision: Some(5),
        runtime_version_agrees: true,
        retired_at_agrees: true,
        pending: Some(true),
        has_lease: true,
        lease_expiry_agrees: true,
    };
    assert!(summary_row_accepted(row));
    for field in 0..expected.len() {
        let mut foreign = row;
        foreign.observed[field] = Some("other");
        assert!(!summary_row_accepted(foreign), "{field}");
    }
    type Change = fn(&mut SummaryRow<'_>);
    let changes: [(&str, Change); 10] = [
        ("shape", |row| row.shape.has_name = false),
        ("rotating", |row| row.shape.status = SandboxStatus::Rotating),
        ("credential", |row| row.credential_valid = false),
        ("creation time", |row| row.created_at_read = false),
        ("parked update", |row| row.update_parked = true),
        ("revision", |row| row.stored_revision = Some(6)),
        ("runtime version", |row| row.runtime_version_agrees = false),
        ("retirement", |row| row.retired_at_agrees = false),
        ("pending", |row| row.pending = Some(false)),
        ("lease expiry", |row| row.lease_expiry_agrees = false),
    ];
    for (part, change) in changes {
        let mut changed = row;
        change(&mut changed);
        assert!(!summary_row_accepted(changed), "{part}");
    }
}
