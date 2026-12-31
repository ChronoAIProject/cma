use super::*;
use mongodb::error::{CommandError, ErrorKind, WriteError, WriteFailure};

#[test]
fn only_the_real_write_duplicate_qualifies_during_insert() {
    let write_error = |code| {
        let decoded: WriteError = mongodb::bson::deserialize_from_document(doc! {"code": code})
            .expect("MongoDB write error fixture");
        ErrorKind::Write(WriteFailure::WriteError(decoded))
    };
    let command: CommandError = mongodb::bson::deserialize_from_document(doc! {"code": 11000_i32})
        .expect("MongoDB command error fixture");
    let duplicate = write_error(11000_i32);

    assert!(duplicate_key(true, &duplicate));
    assert!(!duplicate_key(false, &duplicate));
    assert!(!duplicate_key(true, &write_error(11001_i32)));
    assert!(!duplicate_key(true, &ErrorKind::Command(command)));
}

#[test]
fn standing_bson_key_and_wire_states_keep_their_original_shape() {
    use super::super::CreditState;
    let key = doc! {"issuer": "nyxid", "service": "cma", "payer": "person"};
    for (tag, state) in [
        ("not_billed", CreditState::NotBilled),
        ("normal", CreditState::Normal),
        ("restricted", CreditState::Restricted),
    ] {
        let saved = doc! {
            "_id": &key,
            "version": 1_i64,
            "stop_write": 0_i64,
            "pending_refresh": false,
            "standing": {
                "highest_revision": 9_i64,
                "last": {
                    "revision": 8_i64,
                    "restricted_since_revision": 6_i64,
                    "exhausted_credit": true,
                    "observed_at_ms": 100_i64,
                    "valid_until_ms": 200_i64,
                    "state": tag,
                    "low": true,
                },
            },
        };
        let mut row: StandingRow = mongodb::bson::deserialize_from_document(saved.clone())
            .expect("retained standing fixture");
        let standing = row.read(&key).expect("retained and requested keys agree");
        assert_eq!(standing.highest_revision, 9);
        assert_eq!(
            standing.last,
            Some(StandingEvidence {
                revision: 8,
                restricted_since_revision: Some(6),
                exhausted_credit: true,
                observed_at_ms: 100,
                valid_until_ms: 200,
                state,
                low: true,
            })
        );
        assert!(matches!(
            row.read(&doc! {"issuer": "nyxid", "service": "cma", "payer": "other"}),
            Err(CreditStandingStoreError::Invalid)
        ));
        row.standing = credit_standing_to_wire(standing);
        assert_eq!(mongodb::bson::serialize_to_document(&row).unwrap(), saved);
        row.version = 0;
        assert!(matches!(
            row.read(&key),
            Err(CreditStandingStoreError::Invalid)
        ));
        row.version = 1;
        row.stop_write = -1;
        assert!(matches!(
            row.read(&key),
            Err(CreditStandingStoreError::Invalid)
        ));
    }
}

#[test]
fn standing_bson_preserves_absent_evidence_and_legacy_episode_default() {
    let key = doc! {"issuer": "nyxid", "service": "cma", "payer": "person"};
    for last in [
        mongodb::bson::Bson::Null,
        doc! {
            "revision": 8_i64,
            "exhausted_credit": false,
            "observed_at_ms": 100_i64,
            "valid_until_ms": 200_i64,
            "state": "normal",
            "low": false,
        }
        .into(),
    ] {
        let saved = doc! {
            "_id": &key,
            "version": 1_i64,
            "stop_write": 0_i64,
            "pending_refresh": false,
            "standing": {"highest_revision": 9_i64, "last": &last},
        };
        let mut row: StandingRow = mongodb::bson::deserialize_from_document(saved.clone()).unwrap();
        let standing = row.read(&key).unwrap();
        assert_eq!(standing.last.is_none(), last == mongodb::bson::Bson::Null);
        assert_eq!(
            standing
                .last
                .and_then(|item| item.restricted_since_revision),
            None
        );
        row.standing = credit_standing_to_wire(standing);
        assert_eq!(mongodb::bson::serialize_to_document(&row).unwrap(), saved);
    }
}
