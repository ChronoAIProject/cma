use super::{acknowledged_abort_reply, is_transaction_write_conflict};

#[test]
fn abort_custody_requires_an_unqualified_success_reply() {
    use mongodb::bson::{doc, Bson};
    for ok in [Bson::Int32(1), Bson::Int64(1), Bson::Double(1.0)] {
        assert!(acknowledged_abort_reply(&doc! {"ok":ok.clone()}));
        for field in ["writeConcernError", "errorLabels"] {
            let mut reply = doc! {"ok":ok.clone()};
            reply.insert(field, Bson::Null);
            assert!(!acknowledged_abort_reply(&reply));
        }
    }
    for reply in [
        doc! {},
        doc! {"ok":0},
        doc! {"ok":"1"},
        doc! {"ok":true},
        doc! {"ok":1.0,"errorLabels":[]},
        doc! {"ok":1.0,"writeConcernError":{"code":64}},
    ] {
        assert!(!acknowledged_abort_reply(&reply));
    }
}

#[test]
fn retry_requires_a_confirmed_command_or_write_conflict() {
    use mongodb::{
        bson::{deserialize_from_document, doc},
        error::{Error, ErrorKind, WriteFailure},
    };

    let transient = "TransientTransactionError";
    let unknown = "UnknownTransactionCommitResult";
    for (code, labels, expected) in [
        (112, &[][..], false),
        (112, &[transient][..], true),
        (112, &[unknown][..], false),
        (112, &[transient, unknown][..], false),
        (113, &[transient][..], false),
        (11_000, &[][..], false),
    ] {
        let evidence = doc! {
            "code": code, "codeName": "Fixture", "errmsg": "synthetic failure",
            "errorLabels": labels,
        };
        let concern = deserialize_from_document(evidence.clone()).unwrap();
        let error = Error::from(ErrorKind::Write(WriteFailure::WriteConcernError(concern)));
        assert!(!is_transaction_write_conflict(&error));

        let command = deserialize_from_document(evidence.clone()).unwrap();
        let write = deserialize_from_document(evidence).unwrap();
        for kind in [
            ErrorKind::Command(command),
            ErrorKind::Write(WriteFailure::WriteError(write)),
        ] {
            // Keep the driver label set while supplying each original kind.
            let mut error = error.clone();
            *error.kind = kind;
            assert_eq!(
                is_transaction_write_conflict(&error),
                expected,
                "code {code}, labels {labels:?}, kind {:?}",
                error.kind
            );
        }
    }
}
