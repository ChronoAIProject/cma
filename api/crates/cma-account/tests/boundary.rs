#[test]
fn cohort_scan_binds_the_exclusive_bson_cursor() {
    use cma_account::cohort_scan_policy::cohort_scan_query;
    use mongodb::bson::{oid::ObjectId, Bson};

    let first = cohort_scan_query::<&Bson>("activity", None);
    assert_eq!(first.collection, "activity");
    assert_eq!(
        (first.sort, first.hint, first.limit),
        (("_id", 1), "_id_", 500)
    );
    assert!(first.continuation.is_none());

    let object = ObjectId::parse_str("0102030405060708090a0b0c").unwrap();
    for after in [Bson::String("$existing-id".into()), Bson::ObjectId(object)] {
        let next = cohort_scan_query("resource_shares", Some(&after));
        assert_eq!(next.collection, "resource_shares");
        assert_eq!(
            (next.sort, next.hint, next.limit),
            (("_id", 1), "_id_", 500)
        );
        let cursor = next.continuation.unwrap();
        assert_eq!(
            (
                cursor.expression,
                cursor.comparison,
                cursor.field,
                cursor.literal
            ),
            ("$expr", "$gt", "$_id", "$literal"),
        );
        assert_eq!(cursor.after, &after);
    }
}

#[test]
fn frozen_log_indexes_keep_their_exact_columns() {
    use cma_account::log_keyset::installed;
    use cma_account::log_keyset_policy::{log_order, missing_log_namespace};
    use mongodb::{bson::doc, options::IndexOptions, IndexModel};

    for (collection, fields, unique) in [
        ("agent_log_segments", &["incarnation", "ordinal"][..], true),
        (
            "agent_log_publications",
            &["incarnation", "publication_key"],
            true,
        ),
        (
            "agent_log_admissions",
            &["incarnation", "publication_key"],
            true,
        ),
        (
            "agent_log_evidence",
            &["incarnation", "evidence_generation", "_id"],
            false,
        ),
        ("agent_log_audits", &["audit_id"], true),
        (
            "agent_capacity_recovery_work",
            &["format_version", "_id"],
            false,
        ),
    ] {
        let order = log_order(collection).unwrap();
        assert_eq!((order.prefix, order.direction), ("agent_id", 1));
        assert_eq!(order.fields, fields);
        assert_eq!(order.needs_unique_index, unique);
    }
    assert!(log_order("agent_log").is_none());
    assert!(missing_log_namespace(Some(26)));
    assert!(!missing_log_namespace(Some(13)));
    assert!(!missing_log_namespace(None));

    let audit = "agent_log_audits";
    let keys = doc! {"agent_id": 1, "audit_id": 1};
    let matching = IndexModel::builder()
        .keys(keys.clone())
        .options(IndexOptions::builder().unique(true).build())
        .build();
    let hidden = IndexModel::builder()
        .keys(keys.clone())
        .options(IndexOptions::builder().unique(true).hidden(true).build())
        .build();
    let sparse = IndexModel::builder()
        .keys(keys.clone())
        .options(IndexOptions::builder().unique(true).sparse(true).build())
        .build();
    let partial = IndexModel::builder()
        .keys(keys.clone())
        .options(
            IndexOptions::builder()
                .unique(true)
                .partial_filter_expression(doc! {"audit_id": {"$exists": true}})
                .build(),
        )
        .build();
    let no_uniqueness = IndexModel::builder()
        .keys(keys.clone())
        .options(IndexOptions::default())
        .build();
    let no_options = IndexModel::builder().keys(keys).build();
    let reversed = IndexModel::builder()
        .keys(doc! {"audit_id": 1, "agent_id": 1})
        .options(IndexOptions::builder().unique(true).build())
        .build();
    let wrong_type = IndexModel::builder()
        .keys(doc! {"agent_id": 1_i64, "audit_id": 1})
        .options(IndexOptions::builder().unique(true).build())
        .build();
    let refused = [
        hidden,
        sparse,
        partial,
        no_uniqueness,
        no_options,
        reversed,
        wrong_type,
    ];
    assert!(!installed(audit, &refused));
    assert!(installed(audit, &[refused[0].clone(), matching]));
    let intrinsic = IndexModel::builder()
        .keys(doc! {"agent_id": 1, "format_version": 1, "_id": 1})
        .options(IndexOptions::default())
        .build();
    assert!(installed("agent_capacity_recovery_work", &[intrinsic]));
}

#[test]
fn frozen_log_keysets_keep_exclusive_prefixes() {
    use cma_account::log_keyset_policy::{log_continuation, log_key_values, log_order};
    use mongodb::bson::{oid::ObjectId, Bson};

    let order = log_order("agent_log_evidence").unwrap();
    let id = Bson::ObjectId(ObjectId::parse_str("0102030405060708090a0b0c").unwrap());
    let incarnation = Bson::String("$captured".into());
    let generation = Bson::Int64(57);
    let values = [Some(&incarnation), Some(&generation), Some(&id)];
    let position = log_key_values(order, &values).unwrap();
    assert_eq!(
        position,
        [
            ("incarnation", &incarnation),
            ("evidence_generation", &generation),
            ("_id", &id)
        ]
    );
    assert!(log_key_values(order, &[values[0], None, values[2]]).is_none());
    assert!(log_key_values(order, &values[..2]).is_none());
    let next = log_continuation(&position);
    assert_eq!((next.alternatives, next.comparison), ("$or", "$gt"));
    assert_eq!(next.ranges.len(), 3);
    assert_eq!(next.ranges[0].equal, []);
    assert_eq!(next.ranges[0].greater, ("incarnation", &incarnation));
    assert_eq!(next.ranges[1].equal, [("incarnation", &incarnation)]);
    assert_eq!(next.ranges[1].greater, ("evidence_generation", &generation));
    assert_eq!(
        next.ranges[2].equal,
        [
            ("incarnation", &incarnation),
            ("evidence_generation", &generation)
        ]
    );
    assert_eq!(next.ranges[2].greater, ("_id", &id));
}

#[test]
fn activity_target_requires_a_scalar_concrete_sandbox() {
    use cma_account::identity_activity::sandbox_target;
    use mongodb::bson::doc;

    let resource = "sandbox:concrete-A_9:events";
    let exact = doc! {"record": {"target": {"kind": "resource", "id": resource}}};
    assert_eq!(sandbox_target(&exact), Some("concrete-A_9"));

    for row in [
        doc! {"record": {"target": {"kind": ["resource"], "id": resource}}},
        doc! {"record": {"target": {"kind": "resource", "id": [resource]}}},
        doc! {"record": {"target": {"kind": "resource", "id": "sandbox::events"}}},
        doc! {"record": {"target": {"kind": "resource", "id": "sandbox:concrete-A_9:events:events"}}},
        doc! {"record": {"target": {"kind": "resource", "id": "sandbox:沙箱"}}},
        doc! {"record": {"target": {"kind": "subject", "id": resource}}},
    ] {
        assert_eq!(sandbox_target(&row), None, "{row:?}");
    }
}
