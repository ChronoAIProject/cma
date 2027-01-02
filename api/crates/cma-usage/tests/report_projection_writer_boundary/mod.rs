use cma_usage::{
    report_projection_writer_rules::{
        projection_charge_fits, projection_contributor, projection_embedded_charge,
        projection_family_action, projection_keep_family, projection_manifest_action,
        projection_manifest_size, projection_optional_omit_order, projection_optional_work,
        projection_page_bytes, projection_publication, projection_readback, projection_schema_action,
        projection_scope_allowed,
        projection_source_checks, projection_source_count, projection_write_needs_readback,
        projection_writer_budget, ProjectionCharge, ProjectionCountTarget, ProjectionFamilyAction,
        ProjectionManifestAction, ProjectionReadPath, ProjectionReadback, ProjectionRetainedMarker,
        ProjectionSchemaAction, ProjectionScope,
    },
    sandbox_metrics::MetricsError,
};

#[test]
fn projection_schema_inspects_only_when_enabled_and_refuses_every_recorded_finding() {
    assert_eq!(projection_schema_action(false, None), ProjectionSchemaAction::Ready);
    assert_eq!(projection_schema_action(false, Some(3)), ProjectionSchemaAction::Ready);
    assert_eq!(projection_schema_action(true, None), ProjectionSchemaAction::Inspect);
    assert_eq!(projection_schema_action(true, Some(0)), ProjectionSchemaAction::Ready);
    assert_eq!(projection_schema_action(true, Some(1)), ProjectionSchemaAction::Unavailable);
}

#[test]
fn projection_counts_and_byte_charges_include_every_source() {
    assert_eq!(projection_writer_budget(100, 80, 13), Some(67));
    assert_eq!(projection_writer_budget(100, 80, 81), None);
    assert_eq!(projection_page_bytes(&[3, 8, 2]), Some(13));
    assert_eq!(projection_page_bytes(&[i64::MAX as u64, 1]), None);
    assert!(matches!(projection_embedded_charge(13, 17), ProjectionCharge::Exact(25)));
    assert!(matches!(projection_embedded_charge(13, 4), ProjectionCharge::InvalidEncoding));
    assert!(matches!(projection_embedded_charge(i64::MAX, 6), ProjectionCharge::Busy));
    assert!(projection_charge_fits(25, 25));
    assert!(!projection_charge_fits(26, 25));
    assert!(!projection_charge_fits(-1, 25));
    assert!(projection_source_count(11, 11));
    assert!(!projection_source_count(10, 11));
    assert!(!projection_source_count(u64::MAX, -1));
    let counts = projection_source_checks(11, 17);
    assert!(matches!(counts[0].target, ProjectionCountTarget::Rows));
    assert_eq!(counts[0].expected, 11);
    assert!(matches!(counts[1].target, ProjectionCountTarget::Charts));
    assert_eq!(counts[1].expected, 17);
}

#[test]
fn projection_optional_families_stay_authority_scoped_and_omit_in_order() {
    assert_eq!(
        projection_optional_omit_order(),
        ["chart_explicit_owner", "owner_allocation", "chart_sandbox", "chart_owner"],
    );
    let member = projection_optional_work(false);
    let admin = projection_optional_work(true);
    assert!(member[0].allowed);
    assert!(!member[1].allowed);
    assert!(!member[2].allowed);
    assert!(admin.iter().all(|work| work.allowed));
    assert_eq!([admin[0].seconds, admin[1].seconds, admin[2].seconds], [20, 2, 10]);
    assert!(matches!(projection_manifest_action(Some(25), 25, 4, 0), ProjectionManifestAction::Publish(25)));
    assert!(matches!(projection_manifest_action(Some(0), 25, 0, 0), ProjectionManifestAction::Empty));
    assert!(matches!(
        projection_manifest_action(Some(26), 25, 4, 1),
        ProjectionManifestAction::Omit { family: "owner_allocation", next: 2 }
    ));
    assert!(matches!(projection_manifest_action(None, 25, 4, 4), ProjectionManifestAction::Exhausted));
    assert!(!projection_keep_family(Some("owner_allocation"), "owner_allocation"));
    assert!(projection_keep_family(Some("chart_owner"), "owner_allocation"));
    assert!(projection_keep_family(None, "owner_allocation"));
    assert!(matches!(projection_family_action(Ok(())), ProjectionFamilyAction::Append));
    assert!(matches!(projection_family_action(Err(MetricsError::Busy)), ProjectionFamilyAction::Skip));
    assert!(matches!(
        projection_family_action(Err(MetricsError::Forbidden)),
        ProjectionFamilyAction::Return(MetricsError::Forbidden)
    ));
}

#[test]
fn projection_publication_requires_the_original_generation_and_manifest() {
    let write = projection_publication("report", 3, 11, 17, 25, 100).unwrap();
    assert_eq!(
        (write.report_id, write.generation, write.rows, write.charts, write.charge, write.room),
        ("report", 3, 11, 17, 25, 75)
    );
    assert!(projection_manifest_size(15_728_640));
    assert!(!projection_manifest_size(15_728_641));
    assert!(projection_write_needs_readback(0));
    assert!(!projection_write_needs_readback(1));
    assert!(matches!(
        projection_readback(ProjectionReadPath::Transaction, Some(ProjectionRetainedMarker {
            generation: Some(Some(3)), manifest_equal: Some(Some(true)),
        }), 3),
        ProjectionReadback::Confirmed
    ));
    assert!(matches!(
        projection_readback(ProjectionReadPath::Transaction, Some(ProjectionRetainedMarker {
            generation: Some(Some(3)), manifest_equal: Some(Some(false)),
        }), 3),
        ProjectionReadback::Unavailable
    ));
    assert!(matches!(
        projection_readback(ProjectionReadPath::Majority, Some(ProjectionRetainedMarker {
            generation: None, manifest_equal: None,
        }), 3),
        ProjectionReadback::Wait
    ));
    assert!(matches!(
        projection_readback(ProjectionReadPath::Majority, Some(ProjectionRetainedMarker {
            generation: None, manifest_equal: Some(None),
        }), 3),
        ProjectionReadback::NotPublished
    ));
}

#[test]
fn projection_scope_checks_the_actual_owner_admin_and_sandbox_across_all_entries() {
    let scope = ProjectionScope { principal: "person", admin: false, sandbox: Some("mine") };
    let scopes = [
        ProjectionScope { principal: "other", admin: false, sandbox: Some("mine") },
        ProjectionScope { principal: "person", admin: true, sandbox: Some("mine") },
        ProjectionScope { principal: "person", admin: false, sandbox: Some("other") },
        ProjectionScope { principal: "person", admin: false, sandbox: Some("mine") },
    ];
    assert!(projection_scope_allowed(true, &scopes, &scope));
    assert!(!projection_scope_allowed(false, &scopes, &scope));
    assert!(!projection_scope_allowed(true, &scopes[..3], &scope));
    let row = projection_contributor("person");
    assert_eq!((row.owner, row.kind, row.metric, row.chunk), ("person", "contributor", 0, 0));
}
