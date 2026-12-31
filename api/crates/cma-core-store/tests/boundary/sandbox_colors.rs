use cma_core_store::sandbox_colors::rules::{
    fresh_palette_assignment, palette_store_write, palette_update_confirmed, palette_write,
    validate_palette_header, PaletteHeaderError, PaletteStoreWrite, PaletteWrite,
};

#[test]
fn palette_append_preserves_owner_revision_and_no_overwrite() {
    assert!(matches!(
        palette_store_write("other", 0),
        PaletteStoreWrite::Create {
            owner: "other",
            schema: 1,
            revision: 1
        }
    ));
    let PaletteStoreWrite::Advance(plan) = palette_store_write("owner", 19) else {
        panic!("existing palette revision must allow an append");
    };
    assert_eq!(plan.owner, ("_id", "owner"));
    assert_eq!(plan.previous, ("revision", 19));
    assert_eq!(plan.exclude, ("colors.sandbox_id", "$nin"));
    assert_eq!(plan.set, ("$set", "revision", 20));
    assert_eq!(plan.append, ("$push", "colors", "$each"));
    assert!(matches!(
        palette_store_write("owner", i64::MAX as u64),
        PaletteStoreWrite::InvalidRevision
    ));
}

#[test]
fn palette_revision_uses_the_exact_signed_limit() {
    assert!(matches!(palette_write(0), PaletteWrite::Create { next: 1 }));
    assert!(matches!(
        palette_write(9_223_372_036_854_775_806),
        PaletteWrite::Advance {
            expected: 9_223_372_036_854_775_806,
            next: 9_223_372_036_854_775_807,
        }
    ));
    for invalid in [9_223_372_036_854_775_807, u64::MAX] {
        assert!(matches!(
            palette_write(invalid),
            PaletteWrite::InvalidRevision
        ));
    }
}

#[test]
fn palette_header_reports_the_first_corrupt_field() {
    assert!(matches!(
        validate_palette_header(1, 7, "owner", "owner"),
        Ok(7)
    ));
    assert!(matches!(
        validate_palette_header(2, 0, "wrong", "owner"),
        Err(PaletteHeaderError::Schema)
    ));
    assert!(matches!(
        validate_palette_header(1, 0, "wrong", "owner"),
        Err(PaletteHeaderError::Revision)
    ));
    assert!(matches!(
        validate_palette_header(1, 7, "wrong", "owner"),
        Err(PaletteHeaderError::Owner)
    ));
}

#[test]
fn palette_update_and_assignment_acknowledgements_are_exact() {
    assert!(!palette_update_confirmed(0));
    assert!(palette_update_confirmed(1));
    assert!(palette_update_confirmed(2));
    assert!(fresh_palette_assignment::<u8>(None));
    assert!(!fresh_palette_assignment(Some(&7)));
}

#[tokio::test]
async fn the_store_port_reads_and_writes_one_owner_palette() {
    use super::scripted_peer::{batch, Peer};
    use cma_core_store::CoreStore;
    use layer2_core::{
        sandbox::{
            colors::{OwnerSandboxColors, SandboxColor, SandboxColorStore},
            store::SandboxStoreError,
        },
        SandboxId, SubjectId,
    };
    use mongodb::bson::{doc, serialize_to_bson};

    let owner = SubjectId("owner".into());
    let sandbox = SandboxId("sbx-a".into());
    let color = SandboxColor::parse("#2f96fa").unwrap();
    let stored = doc! {"sandbox_id": "sbx-a", "color": serialize_to_bson(&color).unwrap()};
    let peer = Peer::start([
        batch("sandbox_colors", []),
        batch(
            "sandbox_colors",
            [doc! {"_id": "owner", "document_schema_version": 1_i64, "revision": 3_i64, "colors": [stored.clone()]}],
        ),
    ])
    .await;
    let store = CoreStore::new(peer.client.database("peer"));
    let port: &dyn SandboxColorStore = &store;
    assert_eq!(
        port.owner_colors(&owner).await,
        Ok(OwnerSandboxColors::default())
    );
    let palette = port.owner_colors(&owner).await.unwrap();
    assert_eq!(palette.revision, 3);
    assert_eq!(palette.colors.get(&sandbox), Some(&color));
    for command in peer.commands() {
        assert_eq!(
            command.get_document("filter").unwrap(),
            &doc! {"_id": "owner"}
        );
    }

    let assignments = [(sandbox, color)];
    peer.plan([
        doc! {"ok": 1, "n": 1},
        doc! {"ok": 1, "n": 1, "nModified": 1},
        doc! {"ok": 1, "n": 0, "nModified": 0},
    ]);
    assert_eq!(port.record(&owner, 0, &assignments).await, Ok(()));
    assert_eq!(port.record(&owner, 3, &assignments).await, Ok(()));
    assert_eq!(
        port.record(&owner, 3, &assignments).await,
        Err(SandboxStoreError::Conflict)
    );
    let commands = peer.commands();
    assert_eq!(
        commands[0].get_array("documents").unwrap()[0].as_document(),
        Some(
            &doc! {"_id": "owner", "document_schema_version": 1_i64, "revision": 1_i64, "colors": [stored.clone()]}
        )
    );
    for command in &commands[1..] {
        let update = command.get_array("updates").unwrap()[0]
            .as_document()
            .unwrap();
        assert_eq!(
            update.get_document("q").unwrap(),
            &doc! {"_id": "owner", "revision": 3_i64, "colors.sandbox_id": {"$nin": ["sbx-a"]}}
        );
        assert_eq!(
            update.get_document("u").unwrap(),
            &doc! {"$set": {"revision": 4_i64}, "$push": {"colors": {"$each": [stored.clone()]}}}
        );
    }
}
