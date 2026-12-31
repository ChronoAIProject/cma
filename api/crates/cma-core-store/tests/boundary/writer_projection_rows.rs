use cma_core_store::agent_log_segments::writer_projection::{
    coalesce_evidence_rows,
    rows::{compare_key_bytes, locate, KeyedRow},
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::doc;
use std::cmp::Ordering;

#[test]
fn evidence_key_order_matches_bytes_and_prefixes() {
    assert_eq!(compare_key_bytes(b"a", b"aa"), Ordering::Less);
    assert_eq!(compare_key_bytes(b"b", b"aa"), Ordering::Greater);
    assert_eq!(compare_key_bytes(b"aa", b"aa"), Ordering::Equal);
    assert_eq!(
        compare_key_bytes("α".as_bytes(), "β".as_bytes()),
        Ordering::Less
    );
}

#[test]
fn evidence_lookup_distinguishes_a_match_from_a_gap() {
    let rows = [
        KeyedRow {
            key: b"a".to_vec(),
            row: 1,
        },
        KeyedRow {
            key: b"b".to_vec(),
            row: 2,
        },
    ];
    assert_eq!(locate(&rows, b"a"), Ok(0));
    assert_eq!(locate(&rows, b"aa"), Err(1));
    assert_eq!(locate(&rows, b"c"), Err(2));
}

#[test]
fn latest_bson_row_replaces_only_the_matching_id() {
    let rows = [
        Ok(doc! { "_id": "β", "unfinished": true }),
        Ok(doc! { "_id": "ab", "version": 2_i64 }),
        Ok(doc! { "_id": "a", "version": 1_i64 }),
        Ok(doc! { "_id": "β", "version": 4_i64 }),
        Ok(doc! { "_id": "ab", "version": 5_i64 }),
    ];
    assert_eq!(
        coalesce_evidence_rows(rows).unwrap(),
        vec![
            doc! { "_id": "a", "version": 1_i64 },
            doc! { "_id": "ab", "version": 5_i64 },
            doc! { "_id": "β", "version": 4_i64 },
        ],
    );
    assert!(matches!(
        coalesce_evidence_rows([
            Ok(doc! { "_id": "a" }),
            Err(SandboxStoreError::Corrupt("first encoder failure".into())),
            Ok(doc! { "_id": "a", "version": 9_i64 }),
        ]),
        Err(SandboxStoreError::Corrupt(detail)) if detail == "first encoder failure"
    ));
}
