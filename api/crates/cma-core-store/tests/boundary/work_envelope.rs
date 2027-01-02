use cma_core_store::work_schema::envelope::rules::*;
use cma_sandbox_domain::status::SandboxStatus;

#[test]
fn envelope_rules_keep_every_version_marker_and_field() {
    for renewed in [false, true] {
        assert_eq!(work_version(renewed, true), 4);
        assert_eq!(work_version(renewed, false), if renewed { 3 } else { 1 });
        for prepared in [false, true] {
            for migration in [false, true] {
                let fields = WriterFields {
                    machine_lane: false,
                    image_origin: false,
                    migration,
                    renewed,
                    prepared,
                };
                let work = work_version(renewed, prepared);
                assert_eq!(
                    sandbox_writer_version(fields),
                    if migration { 5 } else { work }
                );
                let image = WriterFields {
                    image_origin: true,
                    ..fields
                };
                assert_eq!(sandbox_writer_version(image), 6);
                let machine = WriterFields {
                    machine_lane: true,
                    ..image
                };
                assert_eq!(sandbox_writer_version(machine), 7);
            }
        }
    }
    assert!(!version_is_supported(None));
    for version in -1..=20 {
        assert_eq!(
            version_is_supported(Some(version)),
            [1, 3, 4, 5, 6, 7].contains(&version)
        );
        assert_eq!(version_is_widened(Some(version)), version == 1);
    }
    assert!(!version_is_widened(None));

    assert_eq!(stored_protocol(Some("renewed_v1")), StoredProtocol::Renewed);
    for value in [Some("renewed_v2"), Some(""), None] {
        assert_eq!(stored_protocol(value), StoredProtocol::Unknown);
        assert_eq!(stored_origin(value), StoredOrigin::Unknown);
    }
    for value in ["managed_desktop", "user_selected"] {
        assert_eq!(stored_origin(Some(value)), StoredOrigin::Image);
    }
    assert_eq!(
        stored_origin(Some("managed_machine")),
        StoredOrigin::Machine
    );

    // The accepted combinations, written out from the retained reader.
    for version in 0..=8 {
        for protocol in [
            StoredProtocol::Absent,
            StoredProtocol::Renewed,
            StoredProtocol::Unknown,
        ] {
            for origin in [
                StoredOrigin::Absent,
                StoredOrigin::Image,
                StoredOrigin::Machine,
                StoredOrigin::Unknown,
            ] {
                for prepared in [false, true] {
                    for migration in [false, true] {
                        let origin_agrees = match version {
                            6 => origin == StoredOrigin::Image,
                            7 => origin == StoredOrigin::Machine && !migration,
                            _ => origin == StoredOrigin::Absent,
                        };
                        let renewed = protocol == StoredProtocol::Renewed;
                        let version_agrees = match version {
                            1 => !renewed && !prepared && !migration,
                            3 => renewed && !prepared && !migration,
                            4 => prepared && !migration,
                            5 => migration,
                            6 | 7 => true,
                            _ => false,
                        };
                        let expected = if !origin_agrees {
                            EnvelopeReading::OriginDisagrees
                        } else if !version_agrees || protocol == StoredProtocol::Unknown {
                            EnvelopeReading::WriterDisagrees
                        } else {
                            EnvelopeReading::Accepted
                        };
                        let stored = StoredEnvelope {
                            version,
                            protocol,
                            origin,
                            prepared,
                            migration,
                        };
                        assert_eq!(envelope_reading(stored), expected, "{stored:?}");
                    }
                }
            }
        }
    }

    for status in [
        SandboxStatus::Provisioning,
        SandboxStatus::Active,
        SandboxStatus::Pausing,
        SandboxStatus::Paused,
        SandboxStatus::Reviving,
        SandboxStatus::Rotating,
        SandboxStatus::Retiring,
        SandboxStatus::Failed,
        SandboxStatus::Retired,
    ] {
        for bound in [None, Some(4)] {
            let expected = match status {
                SandboxStatus::Active => {
                    bound.map_or(GenerationColumn::Empty, GenerationColumn::Generation)
                }
                SandboxStatus::Paused => GenerationColumn::Generation(9),
                _ => GenerationColumn::Unprojected,
            };
            assert_eq!(generation_column(status, bound, 9), expected);
        }
    }
    for stored in [
        StoredGeneration::Absent,
        StoredGeneration::Null,
        StoredGeneration::Integer(4),
        StoredGeneration::Integer(5),
        StoredGeneration::Other,
    ] {
        let absent = stored == StoredGeneration::Absent;
        assert!(generation_agrees(None, stored));
        assert_eq!(
            generation_agrees(Some(None), stored),
            absent || stored == StoredGeneration::Null
        );
        assert_eq!(
            generation_agrees(Some(Some(4)), stored),
            absent || stored == StoredGeneration::Integer(4)
        );
    }

    for (fence, valid) in [(None, false), (Some(-1), false), (Some(0), true)] {
        assert_eq!(stored_fence_is_valid(fence), valid);
    }
    for (operation, owner, fence, originating, complete) in [
        ("op", "member", 3, 1, true),
        ("op", "member", 3, 3, true),
        ("op", "member", 3, 4, false),
        ("op", "member", 3, 0, false),
        ("op", "member", 0, 0, false),
        ("", "member", 3, 1, false),
        ("op", "", 3, 1, false),
    ] {
        assert_eq!(
            lease_identity_is_complete(operation, owner, fence, originating),
            complete
        );
    }
    for blank_allowed in [false, true] {
        for (stored, kept) in [
            (StoredText::Absent, Some(false)),
            (StoredText::Blank, blank_allowed.then_some(true)),
            (StoredText::Text, Some(true)),
            (StoredText::Other, None),
        ] {
            assert_eq!(stored_text_is_kept(stored, blank_allowed), kept);
        }
    }
    for (stored, flag) in [
        (StoredFlag::Absent, Some(false)),
        (StoredFlag::Set(false), Some(false)),
        (StoredFlag::Set(true), Some(true)),
        (StoredFlag::Other, None),
    ] {
        assert_eq!(stored_flag_value(stored), flag);
    }
    for (collection, carries) in [
        ("sandboxes", true),
        ("workspaces", true),
        ("agents", false),
        ("worktrees", false),
    ] {
        assert_eq!(collection_has_envelope(collection), carries);
    }
}

#[test]
fn stored_versions_and_nested_filters_keep_both_integer_widths() {
    use cma_core_store::work_schema::envelope::{query, read, require, versions, SANDBOX_VERSIONS};
    use mongodb::bson::{doc, Bson, Document};

    for version in -1..=20 {
        let supported = SANDBOX_VERSIONS.contains(&i64::from(version));
        assert_eq!(version_is_supported(Some(i64::from(version))), supported);
        for stored in [Bson::Int32(version), Bson::Int64(i64::from(version))] {
            let row = doc! { "document_schema_version": stored.clone() };
            assert_eq!(require(&row).is_ok(), supported);
            let widened = query(row.clone());
            if version == 1 {
                assert_eq!(widened, doc! { "document_schema_version": versions() });
            } else {
                assert_eq!(widened, row);
            }
        }
    }
    for foreign in [Bson::Double(1.0), Bson::String("1".into()), Bson::Null] {
        let row = doc! { "document_schema_version": foreign };
        assert!(require(&row).is_err());
        assert_eq!(query(row.clone()), row);
    }
    let nested = |version: Bson| {
        doc! {
            "$and": [{ "document_schema_version": version.clone() }, { "$or": [{ "document_schema_version": version }] }],
            "record": { "document_schema_version": 1 },
        }
    };
    assert_eq!(
        query(nested(Bson::Int32(1))),
        nested(Bson::Document(versions()))
    );

    let error = |row: Document| read::<Document>(&row).unwrap_err();
    assert_eq!(
        error(doc! { "document_schema_version": 2 }),
        "unsupported ordinary-work envelope"
    );
    assert_eq!(
        error(doc! { "document_schema_version": 1 }),
        "missing work record"
    );
    assert_eq!(
        error(doc! { "document_schema_version": 1, "record": {} }),
        "missing work state"
    );
    // A record that fails both checks reports its origin.
    let both = doc! { "work": { "authority_protocol": "renewed_v1" }, "lifecycle": { "runtime_image_origin": Bson::Null } };
    assert_eq!(
        error(doc! { "document_schema_version": 1, "record": both }),
        "runtime image origin disagrees with ordinary-work envelope"
    );
    let unknown = doc! { "work": { "authority_protocol": Bson::Null } };
    assert_eq!(
        error(doc! { "document_schema_version": 1, "record": unknown }),
        "ordinary-work writer floor disagrees with envelope"
    );
}

#[test]
fn a_stored_lease_reports_its_first_defect() {
    use cma_core_store::work_schema::envelope::sandbox_operation_lease;
    use layer2_core::sandbox::store::SandboxStoreError;
    use mongodb::bson::{doc, Bson, Document};

    let reason = |lease: Bson| match sandbox_operation_lease(&doc! { "op_lease": lease }, |_| {
        Err(SandboxStoreError::Conflict)
    }) {
        Err(SandboxStoreError::Corrupt(reason)) => reason,
        other => panic!("expected a corrupt lease, got {other:?}"),
    };
    for absent in [doc! {}, doc! { "op_lease": Bson::Null }] {
        let lease = sandbox_operation_lease(&absent, |_| Err(SandboxStoreError::Conflict));
        assert!(matches!(lease, Ok(None)));
    }
    assert_eq!(reason(Bson::Int32(1)), "invalid op_lease document");
    for fence in [
        Bson::Int32(-1),
        Bson::Int64(-1),
        Bson::Double(1.0),
        Bson::Null,
    ] {
        assert_eq!(
            reason(Bson::Document(doc! { "op_fence": fence })),
            "invalid op_lease fence"
        );
    }
    for lease in [
        doc! { "op_fence": 1 },
        doc! { "op_fence": 1, "op_kind": "pause_sandbox" },
        doc! { "op_fence": 1_i64, "op_kind": "pause_sandbox", "phase": "executing" },
    ] as [Document; 3]
    {
        assert_eq!(
            reason(Bson::Document(lease)),
            "invalid Sandbox operation metadata"
        );
    }
}

#[test]
fn work_envelope_does_not_interpret_malformed_lifecycle_as_missing() {
    use cma_core_store::work_schema::envelope::{read, take_record};
    use mongodb::bson::{doc, Bson, Document};

    for original in [doc! { "work": {} }, doc! { "work": {}, "lifecycle": {} }] {
        let mut row = doc! { "document_schema_version": 1, "record": original.clone() };
        assert_eq!(read::<Document>(&row), Ok(original.clone()));
        assert_eq!(take_record::<Document>(&mut row), Ok(original));
        assert_eq!(row.get_document("record").unwrap(), &doc! {});
    }
    for invalid in [
        Bson::Null,
        Bson::Boolean(false),
        Bson::Int64(7),
        Bson::String("foreign".into()),
        Bson::Array(vec![]),
    ] {
        let original = doc! { "document_schema_version": 1, "record": {"work": {}, "lifecycle": invalid.clone()} };
        let mut row = original.clone();
        assert_eq!(read::<Document>(&row), Err("invalid work lifecycle".into()));
        assert_eq!(
            take_record::<Document>(&mut row),
            Err("invalid work lifecycle".into())
        );
        assert_eq!(row, original);
        let unknown_version = doc! { "document_schema_version": 2, "record": {"work": {}, "lifecycle": invalid.clone()} };
        assert_eq!(
            read::<Document>(&unknown_version),
            Err("unsupported ordinary-work envelope".into())
        );
        let missing_work = doc! { "document_schema_version": 1, "record": {"lifecycle": invalid} };
        assert_eq!(
            read::<Document>(&missing_work),
            Err("missing work state".into())
        );
    }

    let origin = doc! { "document_schema_version": 1, "record": { "work": {}, "lifecycle": { "runtime_image_origin": "managed_desktop" } } };
    assert_eq!(
        read::<Document>(&origin),
        Err("runtime image origin disagrees with ordinary-work envelope".into())
    );
    let writer = doc! { "document_schema_version": 1, "record": { "work": {"authority_protocol": "renewed_v1"}, "lifecycle": {} } };
    assert_eq!(
        read::<Document>(&writer),
        Err("ordinary-work writer floor disagrees with envelope".into())
    );
}
