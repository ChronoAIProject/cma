use super::*;
use mongodb::error::{
    ErrorKind, WriteFailure, TRANSIENT_TRANSACTION_ERROR, UNKNOWN_TRANSACTION_COMMIT_RESULT,
};

/// A driver failure with `code` and the server's `labels`.
fn failure(code: i32, labels: &[&str]) -> Error {
    let concern = mongodb::bson::deserialize_from_document(mongodb::bson::doc! {
        "code": code, "codeName": "Synthetic", "errmsg": "synthetic failure", "errorLabels": labels,
    })
    .unwrap();
    Error::from(ErrorKind::Write(WriteFailure::WriteConcernError(concern)))
}

#[test]
fn only_a_known_transient_start_failure_is_retried() {
    // WriteConflict, SnapshotUnavailable and NoSuchTransaction as the barrier
    // returns them with the server's transient label.
    for code in [112, 246, 251] {
        assert_eq!(
            after_failed_start(failure(code, &[TRANSIENT_TRANSACTION_ERROR])).unwrap(),
            ReadStart::Retry,
            "code {code}"
        );
        assert!(
            after_failed_start(failure(code, &[])).is_err(),
            "code {code} without the transient label"
        );
    }
    // An uncertain earlier transaction is never retried, transient or not.
    assert!(after_failed_start(failure(
        50,
        &[
            TRANSIENT_TRANSACTION_ERROR,
            UNKNOWN_TRANSACTION_COMMIT_RESULT
        ]
    ))
    .is_err());
    assert!(after_failed_start(failure(2, &[])).is_err());
}
