use cma_usage::{
    report_options_rules::{
        options_access, options_cursor, options_page_size, options_range, options_regex_escape,
        owner_options_source, OptionsRange, OwnerOptionsSource,
    },
    sandbox_metrics::MetricsError,
};

#[test]
fn options_require_current_directory_authority() {
    assert!(matches!(
        options_access(false),
        Err(MetricsError::Forbidden)
    ));
    assert!(options_access(true).is_ok());
    for character in ".+*?()|[]{}^$\\".chars() {
        assert!(options_regex_escape(character));
    }
    for character in "-/_é".chars() {
        assert!(!options_regex_escape(character));
    }
    assert!(matches!(
        owner_options_source(false, "Taylor"),
        OwnerOptionsSource::RetainedSearch
    ));
    assert!(matches!(
        owner_options_source(true, "Taylor"),
        OwnerOptionsSource::DirectorySearch
    ));
    assert!(matches!(
        owner_options_source(false, " \t\u{2003}"),
        OwnerOptionsSource::RetainedIds
    ));
    assert!(matches!(
        owner_options_source(true, ""),
        OwnerOptionsSource::DirectoryAndRetainedIds
    ));
    assert!(matches!(
        options_range(Some("owner-a"), Some("owner-f")),
        OptionsRange::Selected("owner-a")
    ));
    assert!(matches!(
        options_range(None, Some("owner-f")),
        OptionsRange::After("owner-f")
    ));
    assert!(matches!(options_range(None, None), OptionsRange::All));
    assert_eq!(options_page_size(u16::MAX), 65_536);
    assert_eq!(options_page_size(0), 1);
    assert_eq!(options_cursor(4, 3).unwrap(), Some(2));
    assert_eq!(options_cursor(3, 3).unwrap(), None);
    assert!(matches!(
        options_cursor(1, 0),
        Err(MetricsError::Unavailable)
    ));
}

#[cfg(feature = "reporting")]
#[test]
fn owner_options_pipeline_keeps_live_directory_authority() {
    use cma_usage::{
        report_options_storage::option_pipeline,
        sandbox_metrics::{OptionKind, OptionQuery, OwnerContextAccess},
    };
    use mongodb::bson::doc;

    let mut query = OptionQuery {
        kind: OptionKind::Owner,
        search: "  Taylor.(QA)  ".into(),
        owner: None,
        selected: Some("owner-a".into()),
        cursor: None,
        limit: Some(3),
    };
    let (collection, restricted) = option_pipeline(
        &query,
        Some("owner-f"),
        3,
        OwnerContextAccess::DateOnly,
        "users",
        "retained",
    );
    assert_eq!(collection, "users");
    assert_eq!(restricted.len(), 6);
    assert_eq!(
        restricted[0],
        doc! {"$match":{"_id":"owner-a","display_name":{"$regex":r"Taylor\.\(QA\)","$options":"i"}}}
    );
    assert_eq!(
        restricted[2],
        doc! {"$lookup":{"from":"retained","localField":"_id","foreignField":"owner",
        "pipeline":[{"$limit":1},{"$project":{"_id":1}}],"as":"owned"}}
    );
    assert_eq!(restricted[3], doc! {"$match":{"owned.0":{"$exists":true}}});
    let (collection, directory) = option_pipeline(
        &query,
        Some("owner-f"),
        3,
        OwnerContextAccess::DirectoryRead,
        "users",
        "retained",
    );
    assert_eq!(collection, "users");
    assert_eq!(
        directory,
        vec![
            restricted[0].clone(),
            doc! {"$sort":{"_id":1}},
            doc! {"$limit":4_i64},
            doc! {"$project":{"name":"$display_name","first_seen_at":1}},
        ]
    );

    query.selected = None;
    query.search = " \u{2003}".into();
    let (collection, retained_ids) = option_pipeline(
        &query,
        Some("owner-f"),
        3,
        OwnerContextAccess::DateOnly,
        "users",
        "retained",
    );
    assert_eq!(collection, "retained");
    assert_eq!(retained_ids.len(), 6);
    assert_eq!(retained_ids[0], doc! {"$match":{"owner":{"$gt":"owner-f"}}});
    assert_eq!(retained_ids[3], doc! {"$limit":4_i64});
    assert_eq!(
        retained_ids[4],
        doc! {"$lookup":{"from":"users","localField":"_id","foreignField":"_id","as":"identity"}}
    );

    let (collection, merged) = option_pipeline(
        &query,
        Some("owner-f"),
        3,
        OwnerContextAccess::DirectoryRead,
        "users",
        "retained",
    );
    assert_eq!(collection, "users");
    assert_eq!(merged.len(), 8);
    assert_eq!(merged[0], doc! {"$match":{"_id":{"$gt":"owner-f"}}});
    assert_eq!(
        merged[4],
        doc! {"$unionWith":{"coll":"retained","pipeline":retained_ids[..4].to_vec()}}
    );
    assert_eq!(merged[7], doc! {"$limit":4_i64});
}
