use super::{command_error, concern_error, write_error};
use bson::{deserialize_from_document, doc};
use cma_kit_mongo::transactions::{
    commit_with, driver_code, is_confirmed_body_retry, is_duplicate_key, is_transient,
    CommitFailure, CommitOperation, CommitResolution,
};
use mongodb::error::{
    Error, ErrorKind, WriteFailure, TRANSIENT_TRANSACTION_ERROR, UNKNOWN_TRANSACTION_COMMIT_RESULT,
};
use std::collections::VecDeque;

#[test]
fn driver_code_keeps_top_level_payloads() {
    for code in [i32::MIN, 11_000, i32::MAX] {
        for error in [command_error(code), write_error(code)] {
            assert_eq!(driver_code(&error), Some(code));
            assert_eq!(is_duplicate_key(&error), code == 11_000);
            assert_eq!(is_confirmed_body_retry(&error), code == 11_000);
        }
        let concern = concern_error(code, &[]);
        assert_eq!(driver_code(&concern), Some(code));
        assert!(!is_duplicate_key(&concern));
        assert!(!is_confirmed_body_retry(&concern));
    }

    let batch = deserialize_from_document(doc! {
        "writeErrors": [{"index": 0_i32, "code": 11_000_i32, "errmsg": "duplicate"}],
        "writeConcernError": {
            "code": 112_i32, "codeName": "Synthetic", "errmsg": "write concern",
        },
    })
    .unwrap();
    let batch = Error::from(ErrorKind::InsertMany(batch));
    assert_eq!(driver_code(&batch), None);
    assert!(!is_duplicate_key(&batch));
    assert!(!is_confirmed_body_retry(&batch));

    let timeout = Error::from(std::io::Error::new(
        std::io::ErrorKind::TimedOut,
        "synthetic driver timeout",
    ));
    assert_eq!(driver_code(&timeout), None);
    assert!(!is_duplicate_key(&timeout));
    assert!(!is_transient(&timeout));
    assert!(!is_confirmed_body_retry(&timeout));
}

struct CommitReplies(VecDeque<Result<(), Error>>);

impl CommitOperation for CommitReplies {
    type Error = Error;

    async fn commit(&mut self) -> Result<(), CommitFailure<Self::Error>> {
        self.0
            .pop_front()
            .expect("unexpected extra commit call")
            .map_err(CommitFailure::from)
    }
}

#[tokio::test]
async fn commit_classification_keeps_driver_error_and_uncertainty() {
    const UNKNOWN: &str = UNKNOWN_TRANSACTION_COMMIT_RESULT;
    const TRANSIENT: &str = TRANSIENT_TRANSACTION_ERROR;

    // A transient write concern retains its own signed code and unrelated label.
    let mut operation = CommitReplies(VecDeque::from([
        Err(concern_error(
            -112,
            &["SyntheticDetail", "TransientTransactionError"],
        )),
        Ok(()),
    ]));
    let CommitResolution::Retry(returned) = commit_with(&mut operation).await else {
        panic!("expected a confirmed transient failure");
    };
    let ErrorKind::Write(WriteFailure::WriteConcernError(concern)) = returned.kind.as_ref() else {
        panic!("expected the original write concern error");
    };
    assert_eq!(concern.code, -112);
    assert!(returned.contains_label("SyntheticDetail"));
    assert!(returned.contains_label("TransientTransactionError"));
    assert!(!returned.contains_label("UnknownTransactionCommitResult"));
    assert!(matches!(operation.0.front(), Some(Ok(()))));

    for (errors, expected_tag, expected_code) in [
        (vec![concern_error(112, &[TRANSIENT])], "retry", 112),
        (vec![command_error(11_000)], "failed", 11_000),
        (
            vec![
                concern_error(64, &[UNKNOWN, TRANSIENT]),
                concern_error(112, &[TRANSIENT]),
            ],
            "unknown",
            112,
        ),
        (
            vec![concern_error(64, &[UNKNOWN]), write_error(11_000)],
            "unknown",
            11_000,
        ),
        (
            (60..65)
                .map(|code| concern_error(code, &[UNKNOWN]))
                .collect(),
            "unknown",
            64,
        ),
    ] {
        let expected = errors.last().expect("nonempty reply script").clone();
        let replies = errors.into_iter().map(Err).chain([Ok(())]).collect();
        let mut operation = CommitReplies(replies);
        let (tag, returned) = match commit_with(&mut operation).await {
            CommitResolution::Retry(error) => ("retry", error),
            CommitResolution::Unknown(error) => ("unknown", error),
            CommitResolution::Failed(error) => ("failed", error),
            CommitResolution::Committed => panic!("unexpected success after driver errors"),
        };
        assert_eq!(tag, expected_tag);
        assert_eq!(driver_code(&returned), Some(expected_code));
        assert_eq!(returned.to_string(), expected.to_string());
        let expected_kind = format!("{:?}", expected.kind);
        assert_eq!(format!("{:?}", returned.kind), expected_kind);
        for label in [UNKNOWN, TRANSIENT] {
            let expected_label = expected.contains_label(label);
            assert_eq!(returned.contains_label(label), expected_label);
        }
        assert_eq!(operation.0.len(), 1);
        assert!(matches!(operation.0.front(), Some(Ok(()))));
    }

    // Earlier uncertainty affects the resolution. Only the final reply supplies labels.
    for labels in [
        &[][..],
        &[TRANSIENT][..],
        &[UNKNOWN][..],
        &[UNKNOWN, TRANSIENT][..],
    ] {
        let mut replies = VecDeque::new();
        for _ in 0..4 {
            replies.push_back(Err(concern_error(64, &[UNKNOWN, "EarlierReply"])));
        }
        replies.push_back(Err(concern_error(64, labels)));
        replies.push_back(Ok(()));
        let mut operation = CommitReplies(replies);
        let CommitResolution::Unknown(error) = commit_with(&mut operation).await else {
            panic!("the fifth driver error cannot authorize replay");
        };
        assert_eq!(operation.0.len(), 1);
        assert!(matches!(operation.0.front(), Some(Ok(()))));
        assert_eq!(driver_code(&error), Some(64));
        assert_eq!(error.contains_label(UNKNOWN), labels.contains(&UNKNOWN));
        assert_eq!(error.contains_label(TRANSIENT), labels.contains(&TRANSIENT));
        assert!(!error.contains_label("EarlierReply"));
    }
}
