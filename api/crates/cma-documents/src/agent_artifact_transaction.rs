//! Retry decision for an Agent artifact publication body failure.

pub(super) fn retry_artifact_publication_body(transient: bool, duplicate: bool) -> bool {
    transient || duplicate
}
