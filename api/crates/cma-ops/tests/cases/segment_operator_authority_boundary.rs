use cma_ops::segment_operator_authority::{role, verify};
use cma_ops::segment_operator_authority_rules::{
    segment_operator_inventory, SegmentAccess, SegmentRoleCollections,
};
use cma_service_auth::mongodb_authority::MongoAuthorityMode;
use mongodb::bson::{doc, Bson, Document};

const COLLECTIONS: SegmentRoleCollections<'static> = SegmentRoleCollections {
    inventory: &[
        "segments",
        "heads",
        "audits",
        "projections",
        "evidence",
        "gate",
        "admission",
    ],
    heads: "heads",
    segments: "segments",
    audits: "audits",
    projections: "projections",
    evidence: "evidence",
    deletion_records: "erasure",
    legacy_answers: "legacy",
    active_proofs: "active",
    writer_gate: "gate",
};

#[test]
fn operator_roles_keep_exact_order_and_actions() {
    let list = &["listIndexes"][..];
    let read = &["listIndexes", "find"][..];
    let update = &["listIndexes", "find", "update"][..];
    let write = &["listIndexes", "find", "insert", "update"][..];
    let metadata = ("", &["listCollections"][..]);
    for (access, fields, expected) in [
        (
            SegmentAccess::Audit,
            ["createRole", "privileges", "roles"],
            vec![
                ("segments", read),
                ("heads", update),
                ("audits", write),
                ("projections", write),
                ("evidence", write),
                ("gate", read),
                ("admission", read),
                ("agents", &["find", "update"]),
                ("agent_log", &["find", "listIndexes"]),
                metadata,
            ],
        ),
        (
            SegmentAccess::ActiveProof,
            ["createRole", "privileges", "roles"],
            vec![
                ("segments", read),
                ("heads", update),
                ("audits", read),
                ("projections", read),
                ("evidence", list),
                ("gate", list),
                ("admission", list),
                ("agents", &["find", "update"]),
                ("agent_log", &["find", "listIndexes"]),
                ("active", &["find", "insert", "update", "listIndexes"]),
                metadata,
            ],
        ),
        (
            SegmentAccess::LegacyAnswer,
            ["createRole", "roles", "privileges"],
            vec![
                ("agents", &["find", "update"][..]),
                ("agent_log", &["find"]),
                ("sandbox_admissions", &["insert", "update"]),
                ("erasure", &["find"]),
                ("legacy", &["find", "insert", "update", "listIndexes"]),
                metadata,
            ],
        ),
        (
            SegmentAccess::GateRead,
            ["createRole", "privileges", "roles"],
            vec![
                ("segments", list),
                ("heads", list),
                ("audits", list),
                ("projections", list),
                ("evidence", list),
                ("gate", list),
                ("admission", list),
                ("gate", &["find"]),
                metadata,
            ],
        ),
        (
            SegmentAccess::GateWrite,
            ["createRole", "privileges", "roles"],
            vec![
                ("segments", list),
                ("heads", list),
                ("audits", list),
                ("projections", list),
                ("evidence", list),
                ("gate", list),
                ("admission", list),
                ("gate", &["find", "insert", "update"]),
                metadata,
            ],
        ),
    ] {
        let role = role("fixture", access, &COLLECTIONS);
        assert_eq!(role.keys().map(String::as_str).collect::<Vec<_>>(), fields);
        assert_eq!(role.get_str("createRole").unwrap(), "cma_am_log_operator");
        assert!(role.get_array("roles").unwrap().is_empty());
        let expected = expected.into_iter().map(|(collection, actions)| {
            Bson::Document(doc! {"resource": {"db": "fixture", "collection": collection}, "actions": actions.to_vec()})
        }).collect::<Vec<_>>();
        assert_eq!(role.get_array("privileges").unwrap(), &expected);
    }
}

#[test]
fn gate_inventory_needs_both_registrations() {
    for role in [SegmentAccess::GateRead, SegmentAccess::GateWrite] {
        assert_eq!(
            segment_operator_inventory(role, &["admission", "gate"], "gate", "admission"),
            Ok(())
        );
        for inventory in [
            &[][..],
            &["admission"][..],
            &["gate"][..],
            &["gate", "gates"][..],
        ] {
            assert_eq!(
                segment_operator_inventory(role, inventory, "gate", "admission"),
                Err("gate schema is not registered in the verified migration inventory")
            );
        }
    }
    for role in [
        SegmentAccess::Audit,
        SegmentAccess::ActiveProof,
        SegmentAccess::LegacyAnswer,
    ] {
        assert_eq!(
            segment_operator_inventory(role, &[], "gate", "admission"),
            Ok(())
        );
    }
}

fn status(grants: &[Bson]) -> Document {
    doc! {"authInfo":{"authenticatedUsers":[{"user":"example","db":"fixture"}],
    "authenticatedUserPrivileges":grants.to_vec()}}
}

#[test]
fn isolated_credentials_require_exact_grants_after_the_shared_minimum() {
    let access = SegmentAccess::GateRead;
    let role = role("fixture", access, &COLLECTIONS);
    let required = role.get_array("privileges").unwrap();
    let check =
        |mode, grants: &[Bson]| verify(&status(grants), "fixture", mode, access, &COLLECTIONS);
    assert_eq!(check(MongoAuthorityMode::Isolated, required), Ok(()));
    assert_eq!(check(MongoAuthorityMode::SharedSchema, required), Ok(()));
    assert_eq!(
        check(
            MongoAuthorityMode::SharedSchema,
            &required[..required.len() - 1]
        ),
        Err("Agent log operator authority is insufficient")
    );

    let mut reordered = required.clone();
    reordered
        .push(doc! {"resource":{"collection":"gate","db":"fixture"},"actions":["find"]}.into());
    assert_eq!(check(MongoAuthorityMode::Isolated, &reordered), Ok(()));

    for extra in [
        doc! {"resource":{"db":"fixture","collection":"gate"},"actions":["update"]},
        doc! {"resource":{"db":"fixture","collection":"unrelated"},"actions":["find"]},
    ] {
        let mut grants = required.clone();
        grants.push(extra.into());
        assert_eq!(check(MongoAuthorityMode::SharedSchema, &grants), Ok(()));
        assert_eq!(
            check(MongoAuthorityMode::Isolated, &grants),
            Err("operator credential has unreviewed authority")
        );
    }
    let mut malformed = required.clone();
    malformed.push(
        doc! {"resource":{"db":"fixture","collection":"gate","cluster":false},"actions":["find"]}
            .into(),
    );
    assert_eq!(
        check(MongoAuthorityMode::Isolated, &malformed),
        Err("Agent log operator authority is insufficient")
    );
}
