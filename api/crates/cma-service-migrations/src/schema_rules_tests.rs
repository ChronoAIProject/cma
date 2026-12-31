use super::*;

#[test]
fn schema_effect_custody() {
    assert_eq!(schema_mode(true, true), SchemaMode::Describe);
    assert_eq!(schema_mode(false, true), SchemaMode::Inspect);
    assert_eq!(schema_mode(false, false), SchemaMode::Apply);
    assert_eq!(
        migration_update(false, true),
        UpdatePlan::One { upsert: true }
    );
    assert_eq!(
        migration_update(true, false),
        UpdatePlan::Many { upsert: false }
    );
    assert!(schema_absence_failed(Some(&1)));
    assert!(!schema_absence_failed::<u8>(None));
    assert_eq!(check_marker_history::<u8>(None), Ok(()));
    assert_eq!(
        check_marker_history(Some(&2)),
        Err("unsupported legacy migration history")
    );
    let marker = version_marker_plan("ledger", "version", "schema", &[1, 3], 3, 14u8, true);
    assert_eq!(
        (
            marker.collection,
            marker.id,
            marker.field,
            marker.recognized,
            marker.target,
            marker.additional_fields,
            marker.strict_int32
        ),
        ("ledger", "version", "schema", &[1, 3][..], 3, 14u8, true)
    );
}

#[test]
fn schema_index_custody() {
    assert!(namespace_missing(Some(26)));
    assert!(!namespace_missing(Some(48)));
    assert!(can_report_absent_namespace(Some(26), SchemaMode::Inspect));
    assert!(!can_report_absent_namespace(Some(26), SchemaMode::Apply));
    assert!(!can_report_absent_namespace(Some(48), SchemaMode::Inspect));
    assert_eq!(
        exact_index_action(true, SchemaMode::Apply),
        ExactIndexAction::Accepted
    );
    assert_eq!(
        exact_index_action(false, SchemaMode::Inspect),
        ExactIndexAction::InspectPredecessor
    );
    assert_eq!(
        exact_index_action(false, SchemaMode::Apply),
        ExactIndexAction::Refuse
    );
    assert_eq!(
        schema_inspection_missing(false),
        Err("migration index inventory drift")
    );
    assert_eq!(schema_inspection_missing(true), Ok(()));
    let fields = |name, unique, expire_after| IndexFields {
        name,
        unique,
        sparse: None,
        hidden: Some(false),
        expire_after,
        collation_present: false,
    };
    assert!(index_options_match(
        fields(Some("history"), None, Some((5, 9))),
        fields(Some("history"), Some(false), Some((5, 9)))
    ));
    assert!(!index_options_match(
        fields(Some("history"), None, None),
        fields(Some("other"), None, None)
    ));
    assert!(!optional_duration_equal(Some((5, 9)), Some((5, 8))));
    assert!(optional_duration_equal(None, None));
    assert!(same_index_name(Some("history"), Some("history")));
    assert!(!same_index_name(None, None));
    assert!(needs_schema_name(None));
    assert!(!needs_schema_name(Some("")));
    assert!(text_index_key(Some("text")));
    assert!(!text_index_key(Some("TEXT")));
    assert!(text_language_matches(None, Some("english"), "english"));
    assert!(text_language_matches(
        Some("german"),
        Some("german"),
        "english"
    ));
    assert!(!text_language_matches(
        Some("german"),
        Some("english"),
        "english"
    ));
}
