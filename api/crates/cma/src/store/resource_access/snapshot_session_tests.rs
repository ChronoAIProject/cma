use super::*;
use mongodb::error::{
    Error, ErrorKind, WriteFailure, TRANSIENT_TRANSACTION_ERROR, UNKNOWN_TRANSACTION_COMMIT_RESULT,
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
fn only_a_known_transient_failure_retries_an_authorization_read() {
    // WriteConflict, SnapshotUnavailable and NoSuchTransaction all reach the
    // transaction start or the read with the server's transient label.
    for code in [112, 246, 251] {
        assert_eq!(
            retry_or_unavailable(&failure(code, &[TRANSIENT_TRANSACTION_ERROR])),
            Ok(()),
            "code {code}"
        );
        assert_eq!(
            retry_or_unavailable(&failure(code, &[])),
            Err(ResourceAccessStoreError::Unavailable),
            "code {code} without the transient label"
        );
    }
    // An uncertain earlier transaction is never retried, transient or not.
    assert_eq!(
        retry_or_unavailable(&failure(
            50,
            &[
                TRANSIENT_TRANSACTION_ERROR,
                UNKNOWN_TRANSACTION_COMMIT_RESULT
            ]
        )),
        Err(ResourceAccessStoreError::Unavailable)
    );
    assert_eq!(
        retry_or_unavailable(&failure(2, &[])),
        Err(ResourceAccessStoreError::Unavailable)
    );
}
