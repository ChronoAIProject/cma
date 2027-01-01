//! What the stored BSON type of a field means to the Agent log rules.
use super::bson_values::every_value;
use cma_core_store::{
    agent_log_codec::{read_entry, stored_ordinal, turn::StoredOrdinal, turn_log_document},
    agent_log_reader_rules::{ReplyCount, ReplyErrors},
    agent_log_segments::{
        capture_legacy::suffix_rules::{row_membership, SuffixEvent},
        evidence::{header::SeekField, seek_field},
    },
    agent_log_storage::{
        legacy_integrity_rules::{integrity_hash, HashRefusal, StoredHash},
        observed_schema, reply_count, reply_errors, require_complete_audit_batch,
        retention_plan::ObservedSchema,
        stored_hash,
    },
};
use layer2_core::{
    ids::AgentId,
    sandbox::{store::SandboxStoreError, AgentLogEntry, AgentLogKind},
};
use mongodb::bson::{doc, spec::BinarySubtype, Binary, Bson};

/// Only the listed types have a meaning of their own. Every other type gets `other`.
fn assert_views<T: std::fmt::Debug>(
    view: impl Fn(Option<&Bson>) -> T,
    missing: &str,
    own: &[(&str, &str)],
    other: &str,
) {
    assert_eq!(format!("{:?}", view(None)), missing);
    for (kind, value) in every_value() {
        let expected = own
            .iter()
            .find(|(own, _)| *own == kind)
            .map_or(other, |(_, expected)| expected);
        assert_eq!(format!("{:?}", view(Some(&value))), expected, "{kind}");
    }
}

#[test]
fn a_stored_ordinal_keeps_its_type_and_value() {
    assert_views(
        stored_ordinal,
        "Missing",
        &[
            ("Null", "Null"),
            ("Int32", "Int32(2)"),
            ("Int64", "Int64(3)"),
        ],
        "Other",
    );
}

#[test]
fn an_audit_reply_keeps_the_type_of_its_count_and_errors() {
    assert_views(
        reply_count,
        "Missing",
        &[("Int32", "Int32(2)"), ("Int64", "Int64(3)")],
        "Other",
    );
    assert_views(reply_errors, "Missing", &[("Array", "List(1)")], "Other");
    assert_eq!(
        reply_errors(Some(&Bson::Array(vec![]))),
        ReplyErrors::List(0)
    );
    assert_eq!(reply_count(Some(&Bson::Int32(-1))), ReplyCount::Int32(-1));
}

#[test]
fn a_schema_version_keeps_its_type_and_value() {
    let name = |stored: Option<&Bson>| match observed_schema(stored) {
        ObservedSchema::Missing => "Missing".into(),
        ObservedSchema::Int32(version) => format!("Int32({version})"),
        ObservedSchema::Int64(version) => format!("Int64({version})"),
        ObservedSchema::Other => "Other".into(),
    };
    let own = [("Int32", "\"Int32(2)\""), ("Int64", "\"Int64(3)\"")];
    assert_views(name, "\"Missing\"", &own, "\"Other\"");
}

#[test]
fn a_seek_field_is_absent_signed_or_other() {
    let name = |stored: Option<&Bson>| match seek_field(stored) {
        SeekField::Absent => 0,
        SeekField::Int64 => 1,
        SeekField::Other => 2,
    };
    assert_views(name, "0", &[("Int64", "1")], "2");
}

#[test]
fn a_stored_hash_keeps_its_type_subtype_and_bytes() {
    let name = |stored: Option<&Bson>| match stored_hash(stored) {
        StoredHash::Missing => "Missing".into(),
        StoredHash::Binary { generic, bytes } => format!("{generic} {bytes:?}"),
        StoredHash::Other => "Other".to_string(),
    };
    assert_views(
        name,
        "\"Missing\"",
        &[("Binary", "\"true [1]\"")],
        "\"Other\"",
    );
    let named = Bson::Binary(Binary {
        subtype: BinarySubtype::Uuid,
        bytes: vec![7; 32],
    });
    assert_eq!(name(Some(&named)), format!("false {:?}", [7; 32]));
}

#[test]
fn an_integrity_hash_is_a_complete_generic_digest() {
    let read = |generic, bytes: &[u8]| {
        integrity_hash(StoredHash::Binary { generic, bytes }).map(<[u8]>::to_vec)
    };
    assert_eq!(read(true, &[7; 32]), Ok(vec![7; 32]));
    for (generic, length) in [(false, 32), (true, 31), (true, 33), (true, 0)] {
        assert_eq!(read(generic, &vec![7; length]), Err(HashRefusal::Shape));
    }
    assert_eq!(
        integrity_hash(StoredHash::Missing),
        Err(HashRefusal::Missing)
    );
    assert_eq!(
        integrity_hash(StoredHash::Other),
        Err(HashRefusal::NotBinary)
    );
}

#[test]
fn a_log_row_is_read_by_the_type_of_its_ordinal() {
    let entry = AgentLogEntry {
        agent_id: AgentId("agt_turn".into()),
        seq: 7,
        appended_at: "2026-09-05T00:00:01Z".into(),
        kind: AgentLogKind::TurnCompleted { turn_sequence: 5 },
    };
    let row = turn_log_document(&entry, &mut Some(5)).unwrap();
    for (kind, value) in every_value() {
        let mut row = row.clone();
        // Only an integer can be the right ordinal, so both samples get its value.
        row.insert(
            "seq_no",
            match value {
                Bson::Int32(_) => Bson::Int32(3),
                Bson::Int64(_) => Bson::Int64(3),
                other => other,
            },
        );
        let expected = match kind {
            "Null" | "Int32" | "Int64" => Ok(entry.clone()),
            _ => Err(SandboxStoreError::SequenceConflict),
        };
        assert_eq!(read_entry(&row), expected, "{kind}");
        // Without a turn only a row without an ordinal is read.
        row.remove("turn_id");
        let expected = match kind {
            "Null" => Ok(entry.clone()),
            _ => Err(SandboxStoreError::SequenceConflict),
        };
        assert_eq!(read_entry(&row), expected, "{kind} without a turn");
    }
}

#[test]
fn a_suffix_row_with_any_ordinal_names_its_turn() {
    let member =
        |ordinal, recorded| row_membership(ordinal, &SuffixEvent::Message, Some(9), recorded);
    for unindexed in [StoredOrdinal::Missing, StoredOrdinal::Null] {
        for recorded in [None, Some(8), Some(9)] {
            assert!(member(unindexed, recorded));
        }
    }
    for indexed in [
        StoredOrdinal::Int32(2),
        StoredOrdinal::Int64(2),
        StoredOrdinal::Other,
    ] {
        assert!(member(indexed, Some(9)));
        assert!(!member(indexed, Some(8)) && !member(indexed, None));
    }
}

#[test]
fn an_audit_batch_needs_an_integer_count_and_no_error() {
    for (kind, value) in every_value() {
        let complete = match value {
            Bson::Int32(_) => require_complete_audit_batch(&doc! { "n": value }, 2),
            value => require_complete_audit_batch(&doc! { "n": value }, 3),
        };
        assert_eq!(
            complete.is_ok(),
            matches!(kind, "Int32" | "Int64"),
            "{kind}"
        );
        let reply = doc! { "n": 2, "writeErrors": value_of(kind) };
        assert!(require_complete_audit_batch(&reply, 2).is_err(), "{kind}");
    }
    for expected in [0, 2, usize::MAX] {
        assert!(require_complete_audit_batch(&doc! {}, expected).is_err());
        assert!(require_complete_audit_batch(&doc! { "n": -1 }, expected).is_err());
    }
    let empty = doc! { "n": 0, "writeErrors": [] };
    assert!(require_complete_audit_batch(&empty, 0).is_ok());
}

fn value_of(kind: &str) -> Bson {
    let found = every_value().into_iter().find(|(name, _)| *name == kind);
    found.unwrap().1
}
