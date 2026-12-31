//! The frozen recovery carrier is checked on its stored BSON, before typed decoding.
use cma_core_store::agent_capacity_recovery::records::shape::validate;
use mongodb::bson::{doc, spec::BinarySubtype, Binary, Bson, Document};

const AT: &str = "2026-08-01T00:00:00Z";

fn digest() -> Bson {
    Bson::Binary(Binary {
        subtype: BinarySubtype::Generic,
        bytes: vec![7; 32],
    })
}

fn carrier() -> Document {
    let hex = "a".repeat(64);
    doc! {
        "_id": format!("capacity-recovery:{hex}"), "format_version": 2_i64, "agent_id": "agt_fixture",
        "work": {
            "format_version": 1_i32,
            "request": {
                "agent_id": "agt_fixture", "creation_key": "create", "creation_fingerprint": &hex,
                "failure_seq": 2_i64, "requested_at": AT,
            },
            "target": {
                "agent_id": "agt_fixture", "creation_key": "create", "creation_fingerprint": &hex,
                "conversation_id": "conversation", "conversation_generation": 1_i64,
                "runtime": {"runtime_id": "runtime", "runtime_version": "image", "bound_at": AT},
                "home_identity": "home",
                "original_open": {
                    "step": "open_conversation", "operation_id": "open", "request_sha256": &hex,
                    "completed_at": AT,
                },
                "active_turn": Bson::Null, "input_sha256": &hex,
            },
            "phase": "admitted", "revision": 1_i64, "attempts": 0_i64, "next_fence": 1_i64,
            "lease": Bson::Null, "ready_at": AT, "completed_at": Bson::Null,
        },
        "result": {
            "agent_digest": digest(), "logs_digest": digest(), "agent_revision": 2_i64,
            "through_seq": 2_i64, "published_at": AT,
        },
    }
}

fn changed(path: &[&str], value: Option<Bson>) -> Document {
    let mut row = carrier();
    let (key, parents) = path.split_last().unwrap();
    let mut at = &mut row;
    for parent in parents {
        at = at.get_document_mut(*parent).unwrap();
    }
    match value {
        Some(value) => at.insert(*key, value),
        None => at.remove(key),
    };
    row
}

#[test]
fn stored_carrier_keeps_every_field_type_and_refuses_each_other_form() {
    validate(&carrier()).expect("a complete stored carrier");
    for (path, value) in [
        (&["format_version"][..], Bson::Int32(2)),
        (&["_id"], "capacity-recovery:short".into()),
        (&["agent_id"], "".into()),
        (&["extra"], true.into()),
        (&["work", "format_version"], Bson::Int64(1)),
        (&["work", "phase"], "unknown".into()),
        (&["work", "revision"], Bson::Int64(0)),
        (&["work", "lease"], "holder".into()),
        (&["work", "ready_at"], "2026-08-01T00:00:00+00".into()),
        (&["work", "request", "failure_seq"], Bson::Int64(1)),
        (
            &["work", "request", "creation_fingerprint"],
            "A".repeat(64).into(),
        ),
        (&["work", "target", "active_turn"], Bson::Int64(0)),
        (&["work", "target", "input_sha256"], "g".repeat(64).into()),
        (&["work", "target", "runtime", "boot_id"], Bson::Null),
        (
            &["work", "target", "runtime", "provision_generation"],
            Bson::Int64(0),
        ),
        (
            &["work", "target", "original_open", "step"],
            "publish_ready".into(),
        ),
        (&["result", "agent_digest"], "digest".into()),
        (&["result", "through_seq"], Bson::Int64(1)),
    ] {
        validate(&changed(path, Some(value))).expect_err(&format!("changed {path:?}"));
    }
    for path in [
        &["result"][..],
        &["work", "lease"],
        &["work", "target", "active_turn"],
        &["work", "target", "runtime", "bound_at"],
        &["result", "published_at"],
    ] {
        validate(&changed(path, None)).expect_err(&format!("missing {path:?}"));
    }
    let runtime = &["work", "target", "runtime"];
    for (key, value) in [
        ("boot_id", Bson::from("boot")),
        ("provision_generation", Bson::Int64(3)),
    ] {
        let path = [&runtime[..], &[key]].concat();
        validate(&changed(&path, Some(value))).expect("a stored runtime option");
    }
}
