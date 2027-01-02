use cma_core_store::work_lease_update::{
    acquisition, replacement,
    rules::{acquisition_is_short, retain_work_step, WorkFormatFields},
    OwnRuntimeVersions,
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, Bson};

#[test]
fn replacement_and_acquisition_keep_lease_and_schema_contracts() {
    let versions = OwnRuntimeVersions {
        migration: 5,
        image_origin: 6,
        managed_machine: 7,
    };
    assert!(!retain_work_step(true, None));
    assert!(!retain_work_step(
        true,
        Some(WorkFormatFields {
            authority_protocol: false,
            historical_step: true
        })
    ));
    assert!(retain_work_step(
        true,
        Some(WorkFormatFields {
            authority_protocol: false,
            historical_step: false
        })
    ));
    assert!(!acquisition_is_short(Some("renewed_v2")));
    assert!(acquisition_is_short(Some("renewed_v1")));

    let fields = doc! {
        "document_schema_version": 6_i64,
        "work_lease_expires_at": "2026-01-01T00:00:20Z",
        "record": {"work": {"authority_protocol": "renewed_v1"}},
    };
    let ordinary = replacement(fields.clone(), versions).unwrap();
    assert_eq!(
        ordinary[0]
            .get_document("$set")
            .unwrap()
            .get_document("document_schema_version")
            .unwrap(),
        &doc! {"$cond": [
            {"$and": [{"$eq": ["$document_schema_version", 3_i64]},
                {"$not": [{"$in": [{"$literal": 6_i64}, [5_i64, 6_i64, 7_i64]]}]}]},
            3_i64, {"$literal": 6_i64},
        ]}
    );

    let short = acquisition(fields, versions).unwrap();
    let deadline = doc! {
        "$dateToString": {
            "format": "%Y-%m-%dT%H:%M:%SZ",
            "date": {"$min": [
                {"$toDate": "$work_lease_expires_at"},
                {"$dateAdd": {"startDate": "$$NOW", "unit": "second", "amount": 15_i64}},
            ]},
            "timezone": "UTC",
        },
    };
    assert_eq!(short.len(), 2);
    assert_eq!(short[0], ordinary[0]);
    assert_eq!(
        short[1],
        doc! {"$set": {
            "work_lease_expires_at": deadline.clone(), "record.work.lease.expires_at": deadline,
        }}
    );
    let long = acquisition(
        doc! {"record": {"work": {"authority_protocol": "renewed_v2"}}},
        versions,
    )
    .unwrap();
    assert_eq!(long.len(), 1);
}

#[test]
fn a_replacement_keeps_its_exact_lease_expressions() {
    let versions = OwnRuntimeVersions {
        migration: 5,
        image_origin: 6,
        managed_machine: 7,
    };
    let record = doc! {"work": {"authority_protocol": "renewed_v1", "lease": {
        "holder": "member", "fence": 4_i64, "expires_at": "2026-01-01T00:00:20Z",
    }}};
    let update = replacement(
        doc! {
            "document_schema_version": 1_i64,
            "work_lease_expires_at": "2026-01-01T00:00:20Z",
            "record": record.clone(),
        },
        versions,
    )
    .unwrap();
    let same = doc! {"$and": [
        {"$eq": ["$record.work.lease.holder", {"$literal": "member"}]},
        {"$eq": ["$record.work.lease.fence", {"$literal": 4_i64}]},
    ]};
    let kept = doc! {"$mergeObjects": ["$$nextRecord", {"work": {
        "$mergeObjects": ["$$nextRecord.work", {"lease": {
            "$mergeObjects": ["$$nextRecord.work.lease", {"expires_at": "$record.work.lease.expires_at"}],
        }}],
    }}]};
    let next = doc! {"$let": {
        "vars": {"nextRecord": {"$literal": record}},
        "in": {"$cond": [same.clone(), kept, "$$nextRecord"]},
    }};
    let promoted = doc! {"$eq": ["$document_schema_version", 3_i64]};
    let set = update[0].get_document("$set").unwrap();
    assert_eq!(
        set.get("record"),
        Some(&Bson::Document(
            doc! {"$let": {"vars": {"next": next}, "in": {
                "$cond": [
                    promoted.clone(),
                    {"$mergeObjects": ["$$next", {"work": {"$mergeObjects": ["$$next.work", {"authority_protocol": "renewed_v1"}]}}]},
                    "$$next",
                ],
            }}}
        ))
    );
    assert_eq!(
        set.get("work_lease_expires_at"),
        Some(&Bson::Document(doc! {"$cond": [
            same, "$work_lease_expires_at", {"$literal": "2026-01-01T00:00:20Z"},
        ]}))
    );
    assert_eq!(
        set.get("document_schema_version"),
        Some(&Bson::Document(doc! {"$cond": [
            {"$and": [promoted, {"$not": [{"$in": [{"$literal": 1_i64}, [5_i64, 6_i64, 7_i64]]}]}]},
            3_i64,
            {"$literal": 1_i64},
        ]}))
    );
}

#[test]
fn a_submitted_record_that_cannot_be_read_is_refused() {
    let versions = cma_core_store::work_lease_update::OWN_RUNTIME_VERSIONS;
    let corrupt = || {
        Err(SandboxStoreError::Corrupt(
            "invalid work record in a replacement".into(),
        ))
    };
    for record in [
        Bson::Null,
        "text".into(),
        doc! {"work": Bson::Null}.into(),
        doc! {"work": 7_i64}.into(),
        doc! {"work": {"lease": Bson::Null}}.into(),
        doc! {"work": {"lease": "member"}}.into(),
    ] {
        let fields = doc! {"record": record};
        assert_eq!(replacement(fields.clone(), versions), corrupt(), "{fields}");
        assert_eq!(acquisition(fields.clone(), versions), corrupt(), "{fields}");
    }
    // Only an acquisition reads the protocol.
    let protocol = doc! {"record": {"work": {"authority_protocol": 1_i64}}};
    assert_eq!(acquisition(protocol.clone(), versions), corrupt());
    assert!(replacement(protocol, versions).is_ok());
    for fields in [doc! {"at": 1_i64}, doc! {"record": {"at": 1_i64}}] {
        let plain = fields
            .iter()
            .map(|(name, value)| (name.clone(), doc! {"$literal": value.clone()}.into()))
            .collect::<mongodb::bson::Document>();
        for update in [
            replacement(fields.clone(), versions),
            acquisition(fields.clone(), versions),
        ] {
            assert_eq!(update, Ok(vec![doc! {"$set": plain.clone()}]));
        }
    }
}
